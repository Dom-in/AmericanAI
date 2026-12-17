//! UI Automation: read a window's accessibility tree and act on its elements
//! through UIA control patterns.
//!
//! Patterns (Invoke, Value, Toggle, ...) talk to the application's
//! accessibility provider directly. They do not move the mouse, do not type on
//! the keyboard and work on windows that are covered or in the background, so
//! they are the default way to drive an application. Applications without
//! accessibility support (most games) need [`crate::input`] instead.
//!
//! # Classic Win32 controls and the foreground
//!
//! Standard Win32 controls (`Button`, `Edit`...) have no accessibility
//! provider of their own; Windows supplies client-side proxies for them.
//! Observed on Windows 11 against this crate's fixture: the proxy's
//! `SetValue` **brought the application to the foreground**, and so did
//! `BM_CLICK` (the button takes the keyboard focus, and a process that holds
//! foreground rights - any process started from the foreground application -
//! is then activated). A background test must not take the focus away from
//! whoever is using the machine, so for exactly those controls the default
//! action functions use the control's own messages instead:
//!
//! * `Edit` + set value: `WM_SETTEXT`;
//! * push button + invoke: the `BN_CLICKED` notification is posted to the
//!   button's parent, which is what the button itself does when pressed;
//! * checkbox + toggle/invoke: the check state is advanced with
//!   `BM_SETCHECK` (auto checkboxes), then `BN_CLICKED` is posted.
//!
//! Every action reports the route it took ([`ActionVia`]). The `*_pattern`
//! variants always use the UIA pattern, focus change included. Radio buttons
//! and every application with real providers (WPF, WinUI, Qt,
//! Chromium/Electron) always go through their patterns.
//!
//! The API is stateless: every call takes the top-level window and a
//! [`Selector`] and resolves the element afresh, so nothing here holds COM
//! references and every type can be serialised and handed to a model. All COM
//! work runs on one dedicated worker thread owned by the crate.

use crate::error::{Result, WinTestError};
use crate::selector::Selector;
use crate::sys;
use crate::types::{Deadline, Rect, WindowHandle};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Control patterns this crate can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiPattern {
    Invoke,
    Value,
    Toggle,
    SelectionItem,
    ExpandCollapse,
    Scroll,
    ScrollItem,
    Text,
}

impl UiPattern {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Invoke => "invoke",
            Self::Value => "value",
            Self::Toggle => "toggle",
            Self::SelectionItem => "selection_item",
            Self::ExpandCollapse => "expand_collapse",
            Self::Scroll => "scroll",
            Self::ScrollItem => "scroll_item",
            Self::Text => "text",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToggleState {
    Off,
    On,
    Indeterminate,
}

/// The properties of one UI element at the moment it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiElement {
    /// UIA control type name: `Button`, `Edit`, `Text`, `CheckBox`, `Window`, ...
    pub control_type: String,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    /// UI framework reported by the provider: `Win32`, `WPF`, `XAML`,
    /// `WinForm`, `Chrome`, `Qt`... Empty when not reported.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub framework: String,
    /// Value-pattern value (text of an edit box etc.), when the element has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_state: Option<ToggleState>,
    /// Bounding rectangle in physical screen pixels.
    pub bounds: Rect,
    pub enabled: bool,
    pub focusable: bool,
    pub offscreen: bool,
    pub patterns: Vec<UiPattern>,
    /// The element's own window handle, when it is backed by one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_window: Option<WindowHandle>,
}

impl UiElement {
    pub fn supports(&self, p: UiPattern) -> bool {
        self.patterns.contains(&p)
    }

    /// The text a user would read from the element: its value if it has a
    /// non-empty one, otherwise its accessible name.
    pub fn display_text(&self) -> &str {
        match self.value.as_deref() {
            Some(v) if !v.is_empty() => v,
            _ => &self.name,
        }
    }

    /// Short human-readable identification for error messages.
    pub fn describe(&self) -> String {
        let mut s = self.control_type.clone();
        if !self.automation_id.is_empty() {
            s.push_str(&format!("#{}", self.automation_id));
        }
        if !self.name.is_empty() {
            s.push_str(&format!(" {:?}", self.name));
        }
        s
    }
}

/// One node of a serialisable accessibility tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiNode {
    #[serde(flatten)]
    pub element: UiElement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<UiNode>,
    /// The element has children that were left out because of the limits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub children_truncated: bool,
}

/// Bounds on a tree snapshot, so it stays small enough to give to a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotLimits {
    /// Levels below the window element to include (0 = the window only).
    pub max_depth: usize,
    /// Total number of nodes.
    pub max_nodes: usize,
    /// Names and values longer than this many characters are cut with an ellipsis.
    pub max_text_chars: usize,
}

impl Default for SnapshotLimits {
    fn default() -> Self {
        Self {
            max_depth: 12,
            max_nodes: 400,
            max_text_chars: 200,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSnapshot {
    pub root: UiNode,
    pub node_count: usize,
    /// Some part of the tree was omitted because a limit was reached.
    pub truncated: bool,
}

/// A flattened pre-order tree as produced by the platform walker.
#[derive(Debug, Clone)]
pub(crate) struct FlatNode {
    pub parent: Option<usize>,
    pub element: UiElement,
    pub children_truncated: bool,
}

/// Limits used when searching (as opposed to snapshotting for a model).
pub(crate) const SEARCH_MAX_DEPTH: usize = 64;
pub(crate) const SEARCH_MAX_NODES: usize = 20_000;

/// How an action reached the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionVia {
    /// A UI Automation control pattern.
    UiaPattern,
    /// The control's native window message (classic Win32 controls only; see
    /// the module documentation).
    WindowMessage,
}

impl std::fmt::Display for ActionVia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::UiaPattern => "UI Automation pattern",
            Self::WindowMessage => "window message",
        })
    }
}

/// The element an action was applied to (as read just before acting) and the
/// route the action took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acted {
    pub element: UiElement,
    pub via: ActionVia,
}

/// Whether classic Win32 controls may be driven by their native message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// Avoid taking the foreground where a native message does the same job.
    Quiet,
    /// Always the UIA pattern.
    PatternOnly,
}

/// Result of an action on the platform layer.
pub(crate) struct ActOutcome {
    pub element: UiElement,
    pub via: ActionVia,
    /// Text read by `UiAction::ReadText` from the Text pattern, if any.
    pub text: Option<String>,
}

/// What to do with the element a selector resolves to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UiAction {
    Invoke,
    SetValue(String),
    Toggle,
    Select,
    Expand,
    Collapse,
    ScrollToPercent { horizontal: f64, vertical: f64 },
    ScrollIntoView,
    SetFocus,
    ReadText,
}

/// Name of a UIA control type id (`UIA_ButtonControlTypeId` = 50000 ...).
pub(crate) fn control_type_name(id: i32) -> String {
    const NAMES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    match usize::try_from(id - 50_000).ok().and_then(|i| NAMES.get(i)) {
        Some(name) => (*name).to_string(),
        None => format!("ControlType{id}"),
    }
}

fn clip(s: &mut String, max_chars: usize) {
    if let Some((idx, _)) = s.char_indices().nth(max_chars) {
        s.truncate(idx);
        s.push('…');
    }
}

fn build_tree(flat: Vec<FlatNode>, max_text_chars: usize) -> Option<UiNode> {
    // Children always follow their parent in pre-order, so folding from the
    // back attaches every completed subtree to its parent.
    let mut slots: Vec<Option<UiNode>> = Vec::with_capacity(flat.len());
    let mut parents = Vec::with_capacity(flat.len());
    for n in flat {
        let mut element = n.element;
        clip(&mut element.name, max_text_chars);
        if let Some(v) = element.value.as_mut() {
            clip(v, max_text_chars);
        }
        parents.push(n.parent);
        slots.push(Some(UiNode {
            element,
            children: Vec::new(),
            children_truncated: n.children_truncated,
        }));
    }
    for i in (1..slots.len()).rev() {
        let node = slots[i].take()?;
        let parent = slots[parents[i]?].as_mut()?;
        parent.children.insert(0, node);
    }
    slots.into_iter().next().flatten()
}

/// Read the accessibility tree of a window, bounded by `limits`.
pub fn snapshot(window: WindowHandle, limits: &SnapshotLimits) -> Result<UiSnapshot> {
    let walked = sys::uia_walk(window, limits.max_depth, limits.max_nodes.max(1))?;
    let node_count = walked.nodes.len();
    let root = build_tree(walked.nodes, limits.max_text_chars).ok_or_else(|| {
        WinTestError::NotFound(format!("accessibility tree of window {:#x}", window.0))
    })?;
    Ok(UiSnapshot {
        root,
        node_count,
        truncated: walked.truncated,
    })
}

impl UiSnapshot {
    /// A compact indented outline, one element per line, for prompts and logs:
    /// `Button "Copy" #102 [invoke] @(120,80 90x26)`.
    pub fn to_outline(&self) -> String {
        fn line(n: &UiNode, depth: usize, out: &mut String) {
            let e = &n.element;
            out.push_str(&"  ".repeat(depth));
            out.push_str(&e.control_type);
            if !e.name.is_empty() {
                out.push_str(&format!(" {:?}", e.name));
            }
            if !e.automation_id.is_empty() {
                out.push_str(&format!(" #{}", e.automation_id));
            }
            if let Some(v) = &e.value {
                out.push_str(&format!(" value={v:?}"));
            }
            if let Some(t) = e.toggle_state {
                out.push_str(&format!(" toggle={t:?}"));
            }
            if !e.patterns.is_empty() {
                let names: Vec<&str> = e.patterns.iter().map(UiPattern::as_str).collect();
                out.push_str(&format!(" [{}]", names.join(",")));
            }
            if !e.enabled {
                out.push_str(" disabled");
            }
            let b = e.bounds;
            out.push_str(&format!(
                " @({},{} {}x{})",
                b.left,
                b.top,
                b.width(),
                b.height()
            ));
            if n.children_truncated {
                out.push_str(" …");
            }
            out.push('\n');
            for c in &n.children {
                line(c, depth + 1, out);
            }
        }
        let mut out = String::new();
        line(&self.root, 0, &mut out);
        out
    }
}

/// Every element matching the selector, in document order.
pub fn find_all(window: WindowHandle, selector: &Selector) -> Result<Vec<UiElement>> {
    sys::uia_find(window, selector)
}

/// The first element matching the selector, or `NotFound`.
pub fn find_first(window: WindowHandle, selector: &Selector) -> Result<UiElement> {
    find_all(window, selector)?
        .into_iter()
        .next()
        .ok_or_else(|| not_found(selector))
}

pub fn exists(window: WindowHandle, selector: &Selector) -> Result<bool> {
    Ok(!find_all(window, selector)?.is_empty())
}

/// Wait until an element matching the selector appears.
pub fn wait_for_element(
    window: WindowHandle,
    selector: &Selector,
    timeout: Duration,
) -> Result<UiElement> {
    wait_for_element_until(window, selector, &Deadline::after(timeout))
}

pub(crate) fn wait_for_element_until(
    window: WindowHandle,
    selector: &Selector,
    deadline: &Deadline,
) -> Result<UiElement> {
    deadline.poll(
        &format!("element {selector}"),
        Duration::from_millis(100),
        || Ok(find_all(window, selector)?.into_iter().next()),
    )
}

pub(crate) fn not_found(selector: &Selector) -> WinTestError {
    WinTestError::NotFound(format!("element {selector}"))
}

fn act(window: WindowHandle, selector: &Selector, action: UiAction, route: Route) -> Result<Acted> {
    let done = sys::uia_act(window, selector, action, route)?;
    Ok(Acted {
        element: done.element,
        via: done.via,
    })
}

/// Activate the element (press a button, follow a link, choose a menu item):
/// the Invoke pattern, or the `BN_CLICKED` notification for a classic Win32 button. Returns once
/// the request has been delivered; the application may process it
/// asynchronously.
pub fn invoke(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Invoke, Route::Quiet)
}

/// [`invoke`], always through the UIA Invoke pattern. For classic Win32
/// buttons this **brings the application to the foreground**.
pub fn invoke_pattern(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Invoke, Route::PatternOnly)
}

/// Replace the element's value (text of an edit box): the Value pattern, or
/// `WM_SETTEXT` for a classic Win32 edit control.
pub fn set_value(window: WindowHandle, selector: &Selector, value: &str) -> Result<Acted> {
    act(
        window,
        selector,
        UiAction::SetValue(value.to_string()),
        Route::Quiet,
    )
}

/// [`set_value`], always through the UIA Value pattern. For classic Win32
/// edit controls this **brings the application to the foreground**.
pub fn set_value_pattern(window: WindowHandle, selector: &Selector, value: &str) -> Result<Acted> {
    act(
        window,
        selector,
        UiAction::SetValue(value.to_string()),
        Route::PatternOnly,
    )
}

/// Flip a checkbox / toggle button: the Toggle pattern, or
/// `BM_SETCHECK` + `BN_CLICKED` for a classic Win32 checkbox.
pub fn toggle(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Toggle, Route::Quiet)
}

/// [`toggle`], always through the UIA Toggle pattern. For classic Win32
/// checkboxes this **brings the application to the foreground**.
pub fn toggle_pattern(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Toggle, Route::PatternOnly)
}

/// Toggle only if needed so the element ends up checked (`true`) or
/// unchecked. Returns the route taken, or `None` when it was already in the
/// requested state and nothing was done.
pub fn set_checked(
    window: WindowHandle,
    selector: &Selector,
    checked: bool,
) -> Result<Option<Acted>> {
    let current = find_first(window, selector)?;
    let want = if checked {
        ToggleState::On
    } else {
        ToggleState::Off
    };
    match current.toggle_state {
        None => Err(WinTestError::PatternUnsupported {
            pattern: "toggle",
            element: current.describe(),
        }),
        Some(state) if state == want => Ok(None),
        Some(_) => toggle(window, selector).map(Some),
    }
}

/// Select a list item, tab, radio button... through the SelectionItem pattern.
pub fn select(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Select, Route::Quiet)
}

pub fn expand(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Expand, Route::Quiet)
}

pub fn collapse(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::Collapse, Route::Quiet)
}

/// Scroll a container to a position given in percent (0..=100) through the
/// Scroll pattern. Pass a negative value to leave an axis unchanged.
pub fn scroll_to_percent(
    window: WindowHandle,
    selector: &Selector,
    horizontal: f64,
    vertical: f64,
) -> Result<Acted> {
    act(
        window,
        selector,
        UiAction::ScrollToPercent {
            horizontal,
            vertical,
        },
        Route::Quiet,
    )
}

/// Bring an item into view through the ScrollItem pattern.
pub fn scroll_into_view(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::ScrollIntoView, Route::Quiet)
}

/// Give the element keyboard focus.
///
/// **Disruptive:** UI Automation brings the element's window to the foreground
/// to do this, taking focus away from whatever the user is working in.
pub fn set_focus(window: WindowHandle, selector: &Selector) -> Result<Acted> {
    act(window, selector, UiAction::SetFocus, Route::PatternOnly)
}

/// Read the element's text: the Text pattern's document text if available,
/// else its Value, else its accessible name. Never changes focus.
pub fn read_text(window: WindowHandle, selector: &Selector) -> Result<String> {
    let done = sys::uia_act(window, selector, UiAction::ReadText, Route::Quiet)?;
    Ok(done
        .text
        .unwrap_or_else(|| done.element.display_text().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(ty: &str, name: &str) -> UiElement {
        UiElement {
            control_type: ty.into(),
            name: name.into(),
            automation_id: String::new(),
            class_name: String::new(),
            framework: String::new(),
            value: None,
            toggle_state: None,
            bounds: Rect::new(1, 2, 11, 7),
            enabled: true,
            focusable: false,
            offscreen: false,
            patterns: vec![],
            native_window: None,
        }
    }

    fn flat(parent: Option<usize>, e: UiElement) -> FlatNode {
        FlatNode {
            parent,
            element: e,
            children_truncated: false,
        }
    }

    #[test]
    fn rebuilds_a_tree_from_preorder_and_keeps_child_order() {
        let nodes = vec![
            flat(None, el("Window", "w")),
            flat(Some(0), el("Pane", "p")),
            flat(Some(1), el("Button", "a")),
            flat(Some(1), el("Button", "b")),
            flat(Some(0), el("Text", "t")),
        ];
        let root = build_tree(nodes, 100).unwrap();
        assert_eq!(root.children.len(), 2);
        let names: Vec<&str> = root.children[0]
            .children
            .iter()
            .map(|c| c.element.name.as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(root.children[1].element.control_type, "Text");
        assert!(build_tree(vec![], 10).is_none());
    }

    #[test]
    fn long_text_is_clipped_on_a_character_boundary() {
        let mut e = el("Edit", "ééééé");
        e.value = Some("abcdefgh".into());
        let root = build_tree(vec![flat(None, e)], 3).unwrap();
        assert_eq!(root.element.name, "ééé…");
        assert_eq!(root.element.value.as_deref(), Some("abc…"));
    }

    #[test]
    fn outline_and_json_are_compact() {
        let mut button = el("Button", "Copy");
        button.automation_id = "102".into();
        button.patterns = vec![UiPattern::Invoke];
        let root = build_tree(
            vec![flat(None, el("Window", "Main")), flat(Some(0), button)],
            100,
        )
        .unwrap();
        let snap = UiSnapshot {
            root,
            node_count: 2,
            truncated: false,
        };
        let outline = snap.to_outline();
        assert!(
            outline.contains("Window \"Main\" @(1,2 10x5)\n"),
            "{outline}"
        );
        assert!(
            outline.contains("  Button \"Copy\" #102 [invoke] @(1,2 10x5)\n"),
            "{outline}"
        );
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["root"]["children"][0]["patterns"][0], "invoke");
        assert!(
            json["root"]["children"][0].get("children").is_none(),
            "empty children are omitted"
        );
        let back: UiSnapshot = serde_json::from_value(json).unwrap();
        assert_eq!(back, snap);
    }

    #[test]
    fn control_type_ids_map_to_names() {
        assert_eq!(control_type_name(50_000), "Button");
        assert_eq!(control_type_name(50_004), "Edit");
        assert_eq!(control_type_name(50_020), "Text");
        assert_eq!(control_type_name(50_032), "Window");
        assert_eq!(control_type_name(50_040), "AppBar");
        assert_eq!(control_type_name(7), "ControlType7");
    }

    #[test]
    fn display_text_prefers_a_non_empty_value() {
        let mut e = el("Edit", "Input:");
        assert_eq!(e.display_text(), "Input:");
        e.value = Some(String::new());
        assert_eq!(e.display_text(), "Input:");
        e.value = Some("typed".into());
        assert_eq!(e.display_text(), "typed");
    }
}
