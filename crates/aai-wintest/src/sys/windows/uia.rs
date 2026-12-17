//! UI Automation through the COM client API.
//!
//! All COM objects live on one dedicated worker thread that joins the
//! multithreaded apartment once and stays alive for the process. Public
//! functions post a closure to it and wait for the reply, so no COM pointer
//! ever crosses a thread boundary and callers may be on any thread (including
//! tokio blocking threads that come and go).

use super::{handle_of, hwnd, win_err, window::to_rect};
use crate::error::{Result, WinTestError};
use crate::selector::Selector;
use crate::sys::WalkedTree;
use crate::types::WindowHandle;
use crate::uia::{
    ActOutcome, ActionVia, FlatNode, Route, SEARCH_MAX_DEPTH, SEARCH_MAX_NODES, ToggleState,
    UiAction, UiElement, UiPattern, control_type_name, not_found,
};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationScrollItemPattern, IUIAutomationScrollPattern, IUIAutomationSelectionItemPattern,
    IUIAutomationTextPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, ToggleState_Indeterminate, ToggleState_On,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_ExpandCollapsePatternId, UIA_FrameworkIdPropertyId,
    UIA_InvokePatternId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_NativeWindowHandlePropertyId,
    UIA_PATTERN_ID, UIA_ScrollItemPatternId, UIA_ScrollPatternId, UIA_SelectionItemPatternId,
    UIA_TextPatternId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId, UIA_ValuePatternId,
    UIA_ValueValuePropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, ES_READONLY, GWL_STYLE, GetDlgCtrlID, GetParent, GetWindowLongW,
    PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COMMAND, WM_SETTEXT,
};
use windows::core::{BSTR, Interface};

/// How long UIA waits for an unresponsive application before giving up on one call.
const PROVIDER_TIMEOUT_MS: u32 = 5_000;
/// How long a caller waits for the worker (a whole tree walk) before giving up.
const WORKER_REPLY_TIMEOUT: Duration = Duration::from_secs(60);

const PATTERNS: [(UIA_PATTERN_ID, UiPattern); 8] = [
    (UIA_InvokePatternId, UiPattern::Invoke),
    (UIA_ValuePatternId, UiPattern::Value),
    (UIA_TogglePatternId, UiPattern::Toggle),
    (UIA_SelectionItemPatternId, UiPattern::SelectionItem),
    (UIA_ExpandCollapsePatternId, UiPattern::ExpandCollapse),
    (UIA_ScrollPatternId, UiPattern::Scroll),
    (UIA_ScrollItemPatternId, UiPattern::ScrollItem),
    (UIA_TextPatternId, UiPattern::Text),
];

/// The COM objects every operation needs; created once on the worker thread.
struct Context {
    automation: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    walker: IUIAutomationTreeWalker,
}

type Job = Box<dyn FnOnce(&Context) + Send>;

fn create_context() -> Result<Context> {
    // SAFETY: standard COM initialisation for this (dedicated) thread. The
    // apartment is intentionally never left: the thread lives as long as the
    // process and holds COM objects the whole time.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| win_err("CoInitializeEx", e))?;
    // SAFETY: creates an in-process COM object; the returned interface is
    // reference-counted by the `windows` crate wrapper.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
            .or_else(|_| unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
            .map_err(|e| win_err("CoCreateInstance(CUIAutomation)", e))?;
    // SAFETY (rest of the function): method calls on valid COM interfaces
    // with by-value arguments.
    if let Ok(v2) = automation.cast::<IUIAutomation2>() {
        unsafe {
            v2.SetConnectionTimeout(PROVIDER_TIMEOUT_MS)
                .map_err(|e| win_err("SetConnectionTimeout", e))?;
            v2.SetTransactionTimeout(PROVIDER_TIMEOUT_MS)
                .map_err(|e| win_err("SetTransactionTimeout", e))?;
        }
    }
    let cache =
        unsafe { automation.CreateCacheRequest() }.map_err(|e| win_err("CreateCacheRequest", e))?;
    let properties = [
        UIA_NamePropertyId,
        UIA_AutomationIdPropertyId,
        UIA_ClassNamePropertyId,
        UIA_FrameworkIdPropertyId,
        UIA_ControlTypePropertyId,
        UIA_BoundingRectanglePropertyId,
        UIA_IsEnabledPropertyId,
        UIA_IsKeyboardFocusablePropertyId,
        UIA_IsOffscreenPropertyId,
        UIA_NativeWindowHandlePropertyId,
        UIA_ValueValuePropertyId,
        UIA_ToggleToggleStatePropertyId,
    ];
    for p in properties {
        unsafe { cache.AddProperty(p) }.map_err(|e| win_err("cache.AddProperty", e))?;
    }
    for (p, _) in PATTERNS {
        unsafe { cache.AddPattern(p) }.map_err(|e| win_err("cache.AddPattern", e))?;
    }
    let walker =
        unsafe { automation.ControlViewWalker() }.map_err(|e| win_err("ControlViewWalker", e))?;
    Ok(Context {
        automation,
        cache,
        walker,
    })
}

fn worker() -> Result<&'static mpsc::Sender<Job>> {
    static WORKER: OnceLock<std::result::Result<mpsc::Sender<Job>, String>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (jobs, queue) = mpsc::channel::<Job>();
            let (ready, started) = mpsc::channel::<std::result::Result<(), String>>();
            std::thread::Builder::new()
                .name("aai-wintest-uia".into())
                .spawn(move || match create_context() {
                    Ok(context) => {
                        // The receiver is waiting in `get_or_init`; if it is
                        // gone there is nobody to serve and the loop ends at once.
                        if ready.send(Ok(())).is_ok() {
                            for job in queue {
                                job(&context);
                            }
                        }
                    }
                    Err(e) => {
                        let _initialiser_gone = ready.send(Err(e.to_string())).is_err();
                    }
                })
                .map_err(|e| format!("spawn UI Automation thread: {e}"))?;
            started
                .recv()
                .map_err(|_| "the UI Automation thread ended during start-up".to_string())??;
            Ok(jobs)
        })
        .as_ref()
        .map_err(|message| WinTestError::Windows {
            op: "start UI Automation",
            message: message.clone(),
        })
}

/// Run `f` on the UI Automation thread and return its result.
fn on_worker<R: Send + 'static>(
    f: impl FnOnce(&Context) -> Result<R> + Send + 'static,
) -> Result<R> {
    let (reply, answer) = mpsc::channel();
    let job: Job = Box::new(move |context| {
        // The caller may have timed out and gone; nothing to do then.
        let _caller_gone = reply.send(f(context)).is_err();
    });
    worker()?.send(job).map_err(|_| WinTestError::Windows {
        op: "UI Automation",
        message: "the worker thread has stopped".into(),
    })?;
    match answer.recv_timeout(WORKER_REPLY_TIMEOUT) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(WinTestError::Timeout {
            what: "the application's UI Automation provider".into(),
            waited_ms: WORKER_REPLY_TIMEOUT.as_millis() as u64,
        }),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(WinTestError::Windows {
            op: "UI Automation",
            message: "the worker dropped the request (it panicked)".into(),
        }),
    }
}

/// Read the cached properties of an element fetched with the context's cache request.
fn read_element(el: &IUIAutomationElement) -> Result<UiElement> {
    let e = |err| win_err("read cached UIA property", err);
    // SAFETY: getters on a valid element whose properties were cached by the
    // request that produced it; they do not call into the target process.
    unsafe {
        let patterns: Vec<UiPattern> = PATTERNS
            .iter()
            .filter(|(id, _)| el.GetCachedPattern(*id).is_ok())
            .map(|(_, p)| *p)
            .collect();
        // Value and toggle state exist only when the pattern does; a failed
        // read there means "not applicable", which is what `None` records.
        let value = el
            .GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()
            .and_then(|p| p.CachedValue().ok())
            .map(|b| b.to_string());
        let toggle_state = el
            .GetCachedPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok()
            .and_then(|p| p.CachedToggleState().ok())
            .map(|s| match s {
                s if s == ToggleState_On => ToggleState::On,
                s if s == ToggleState_Indeterminate => ToggleState::Indeterminate,
                _ => ToggleState::Off,
            });
        let native = el.CachedNativeWindowHandle().map_err(e)?;
        Ok(UiElement {
            control_type: control_type_name(el.CachedControlType().map_err(e)?.0),
            name: el.CachedName().map_err(e)?.to_string(),
            automation_id: el.CachedAutomationId().map_err(e)?.to_string(),
            class_name: el.CachedClassName().map_err(e)?.to_string(),
            framework: el.CachedFrameworkId().map_err(e)?.to_string(),
            value,
            toggle_state,
            bounds: to_rect(el.CachedBoundingRectangle().map_err(e)?),
            enabled: el.CachedIsEnabled().map_err(e)?.as_bool(),
            focusable: el.CachedIsKeyboardFocusable().map_err(e)?.as_bool(),
            offscreen: el.CachedIsOffscreen().map_err(e)?.as_bool(),
            patterns,
            native_window: (!native.0.is_null()).then(|| handle_of(native)),
        })
    }
}

/// A walked tree plus the live elements, index-aligned with `nodes`.
struct LiveTree {
    nodes: Vec<FlatNode>,
    elements: Vec<IUIAutomationElement>,
    truncated: bool,
}

/// `Ok(None)` = no such relative. A null result arrives as an error whose
/// code is a success code; anything else is a real failure.
fn optional(
    found: windows::core::Result<IUIAutomationElement>,
) -> windows::core::Result<Option<IUIAutomationElement>> {
    match found {
        Ok(el) => Ok(Some(el)),
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Depth-first, pre-order walk of the control view under `window`.
fn walk(
    ctx: &Context,
    window: WindowHandle,
    max_depth: usize,
    max_nodes: usize,
) -> Result<LiveTree> {
    // SAFETY: COM calls on valid interfaces; `window` is passed by value and
    // an invalid handle yields an error.
    let root = unsafe {
        ctx.automation
            .ElementFromHandleBuildCache(hwnd(window), &ctx.cache)
    }
    .map_err(|e| {
        WinTestError::NotFound(format!(
            "UI Automation element for window {:#x}: {}",
            window.0,
            e.message()
        ))
    })?;

    let mut tree = LiveTree {
        nodes: Vec::new(),
        elements: Vec::new(),
        truncated: false,
    };
    let mut stack: Vec<(IUIAutomationElement, Option<usize>, usize)> = vec![(root, None, 0)];
    while let Some((el, parent, depth)) = stack.pop() {
        if tree.nodes.len() >= max_nodes {
            tree.truncated = true;
            if let Some(p) = parent {
                tree.nodes[p].children_truncated = true;
            }
            break;
        }
        let index = tree.nodes.len();
        tree.nodes.push(FlatNode {
            parent,
            element: read_element(&el)?,
            children_truncated: false,
        });

        if depth >= max_depth {
            // Only find out whether anything was cut off.
            // SAFETY: COM call on valid interfaces.
            if matches!(
                optional(unsafe { ctx.walker.GetFirstChildElement(&el) }),
                Ok(Some(_))
            ) {
                tree.nodes[index].children_truncated = true;
                tree.truncated = true;
            }
        } else {
            let mut children = Vec::new();
            // SAFETY: COM calls on valid interfaces.
            let mut next =
                optional(unsafe { ctx.walker.GetFirstChildElementBuildCache(&el, &ctx.cache) });
            loop {
                match next {
                    Ok(Some(child)) => {
                        // SAFETY: as above.
                        next = optional(unsafe {
                            ctx.walker
                                .GetNextSiblingElementBuildCache(&child, &ctx.cache)
                        });
                        children.push(child);
                    }
                    Ok(None) => break,
                    Err(e) => {
                        // The UI changed underneath the walk (element removed,
                        // provider timed out). Keep what was read and say so.
                        tracing::debug!(error = %e, "accessibility tree changed during the walk");
                        tree.nodes[index].children_truncated = true;
                        tree.truncated = true;
                        break;
                    }
                }
            }
            for child in children.into_iter().rev() {
                stack.push((child, Some(index), depth + 1));
            }
        }
        tree.elements.push(el);
    }
    Ok(tree)
}

fn matches(tree: &LiveTree, selector: &Selector) -> Vec<usize> {
    let elements: Vec<&UiElement> = tree.nodes.iter().map(|n| &n.element).collect();
    let parents: Vec<Option<usize>> = tree.nodes.iter().map(|n| n.parent).collect();
    selector.select(&elements, &parents)
}

pub(crate) fn uia_walk(
    window: WindowHandle,
    max_depth: usize,
    max_nodes: usize,
) -> Result<WalkedTree> {
    on_worker(move |ctx| {
        let tree = walk(ctx, window, max_depth, max_nodes)?;
        Ok(WalkedTree {
            nodes: tree.nodes,
            truncated: tree.truncated,
        })
    })
}

pub(crate) fn uia_find(window: WindowHandle, selector: &Selector) -> Result<Vec<UiElement>> {
    let selector = selector.clone();
    on_worker(move |ctx| {
        let tree = walk(ctx, window, SEARCH_MAX_DEPTH, SEARCH_MAX_NODES)?;
        Ok(matches(&tree, &selector)
            .into_iter()
            .map(|i| tree.nodes[i].element.clone())
            .collect())
    })
}

/// Fetch a live control pattern, turning "not implemented" into a typed error.
fn pattern<P: Interface>(
    el: &IUIAutomationElement,
    id: UIA_PATTERN_ID,
    name: &'static str,
    described: &UiElement,
) -> Result<P> {
    // SAFETY: COM call on a valid element; the requested interface type
    // matches the pattern id at every call site.
    unsafe { el.GetCurrentPatternAs::<P>(id) }.map_err(|_| WinTestError::PatternUnsupported {
        pattern: name,
        element: described.describe(),
    })
}

/// Send a message and wait (bounded) for the control to process it.
fn send_message(target: HWND, op: &'static str, message: u32, w: usize, l: isize) -> Result<usize> {
    let mut result = 0usize;
    // SAFETY: handle by value; `l` is either an integer or a pointer to a
    // string that the caller keeps alive for this synchronous call (the
    // system marshals WM_SETTEXT's string into the target process); `result`
    // is valid for writes. The timeout bounds a hung application.
    let delivered = unsafe {
        SendMessageTimeoutW(
            target,
            message,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            PROVIDER_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    if delivered.0 == 0 {
        return Err(WinTestError::Windows {
            op,
            message: "the control did not process the message (application hung or control gone)"
                .into(),
        });
    }
    Ok(result)
}

/// Post the `BN_CLICKED` notification a button sends to its parent when it is
/// pressed. Unlike `BM_CLICK` or a synthetic mouse click this does not make
/// the button take the keyboard focus, so the window is not activated.
fn notify_clicked(button: HWND) -> Result<()> {
    // SAFETY: handle-by-value queries and a posted message with integer
    // parameters; invalid handles produce error returns.
    unsafe {
        let parent = GetParent(button).map_err(|e| win_err("GetParent", e))?;
        let id = (GetDlgCtrlID(button) as u32 & 0xFFFF) as usize; // high word 0 = BN_CLICKED
        PostMessageW(
            Some(parent),
            WM_COMMAND,
            WPARAM(id),
            LPARAM(button.0 as isize),
        )
        .map_err(|e| win_err("PostMessage(WM_COMMAND)", e))
    }
}

/// For a classic Win32 control whose UIA proxy would take the foreground
/// first, carry out the action with the control's own messages instead.
/// Returns `false` when the action must go through the UIA pattern.
fn try_native(action: &UiAction, element: &UiElement, route: Route) -> Result<bool> {
    let Some(control) = element.native_window else {
        return Ok(false);
    };
    if route != Route::Quiet || element.framework != "Win32" {
        return Ok(false);
    }
    let target = hwnd(control);
    // SAFETY: reads a window style by handle value.
    let style = unsafe { GetWindowLongW(target, GWL_STYLE) };
    let class = element.class_name.as_str();
    match action {
        UiAction::SetValue(text)
            if class.eq_ignore_ascii_case("Edit") && element.supports(UiPattern::Value) =>
        {
            if style & ES_READONLY != 0 {
                return Err(WinTestError::Assertion {
                    expected: format!("{} to be editable", element.describe()),
                    actual: "it is read-only".into(),
                });
            }
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            send_message(
                target,
                "SendMessageTimeout(WM_SETTEXT)",
                WM_SETTEXT,
                0,
                wide.as_ptr() as isize,
            )?;
            Ok(true)
        }
        UiAction::Invoke | UiAction::Toggle if class.eq_ignore_ascii_case("Button") => {
            // Low nibble of the style is the button type (BS_PUSHBUTTON = 0,
            // BS_CHECKBOX = 2, BS_AUTOCHECKBOX = 3, BS_3STATE = 5,
            // BS_AUTO3STATE = 6, owner-draw / split / command link = 0xB..0xF).
            let auto_states = match style & 0xF {
                0 | 1 | 0xB..=0xF if *action == UiAction::Invoke => None,
                2 | 5 => None, // the application flips the state itself on BN_CLICKED
                3 => Some(2),
                6 => Some(3),
                // Radio buttons (group logic) and anything unusual: use the pattern.
                _ => return Ok(false),
            };
            if let Some(states) = auto_states {
                let current =
                    send_message(target, "SendMessageTimeout(BM_GETCHECK)", BM_GETCHECK, 0, 0)?;
                send_message(
                    target,
                    "SendMessageTimeout(BM_SETCHECK)",
                    BM_SETCHECK,
                    (current + 1) % states,
                    0,
                )?;
            }
            notify_clicked(target)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(crate) fn uia_act(
    window: WindowHandle,
    selector: &Selector,
    action: UiAction,
    route: Route,
) -> Result<ActOutcome> {
    let selector = selector.clone();
    on_worker(move |ctx| {
        let tree = walk(ctx, window, SEARCH_MAX_DEPTH, SEARCH_MAX_NODES)?;
        let index = matches(&tree, &selector)
            .into_iter()
            .next()
            .ok_or_else(|| not_found(&selector))?;
        let (el, found) = (&tree.elements[index], tree.nodes[index].element.clone());
        if !found.enabled && !matches!(action, UiAction::ReadText) {
            return Err(WinTestError::Assertion {
                expected: format!("{} to be enabled", found.describe()),
                actual: "it is disabled".into(),
            });
        }
        if try_native(&action, &found, route)? {
            return Ok(ActOutcome {
                element: found,
                via: ActionVia::WindowMessage,
                text: None,
            });
        }
        let failed = |op: &'static str| move |e| win_err(op, e);
        let mut text = None;
        // SAFETY: COM calls on valid pattern interfaces with by-value arguments.
        unsafe {
            match action {
                UiAction::Invoke => pattern::<IUIAutomationInvokePattern>(
                    el,
                    UIA_InvokePatternId,
                    "invoke",
                    &found,
                )?
                .Invoke()
                .map_err(failed("Invoke"))?,
                UiAction::SetValue(value) => {
                    pattern::<IUIAutomationValuePattern>(el, UIA_ValuePatternId, "value", &found)?
                        .SetValue(&BSTR::from(value.as_str()))
                        .map_err(failed("SetValue"))?
                }
                UiAction::Toggle => pattern::<IUIAutomationTogglePattern>(
                    el,
                    UIA_TogglePatternId,
                    "toggle",
                    &found,
                )?
                .Toggle()
                .map_err(failed("Toggle"))?,
                UiAction::Select => pattern::<IUIAutomationSelectionItemPattern>(
                    el,
                    UIA_SelectionItemPatternId,
                    "selection_item",
                    &found,
                )?
                .Select()
                .map_err(failed("Select"))?,
                UiAction::Expand => pattern::<IUIAutomationExpandCollapsePattern>(
                    el,
                    UIA_ExpandCollapsePatternId,
                    "expand_collapse",
                    &found,
                )?
                .Expand()
                .map_err(failed("Expand"))?,
                UiAction::Collapse => pattern::<IUIAutomationExpandCollapsePattern>(
                    el,
                    UIA_ExpandCollapsePatternId,
                    "expand_collapse",
                    &found,
                )?
                .Collapse()
                .map_err(failed("Collapse"))?,
                UiAction::ScrollToPercent {
                    horizontal,
                    vertical,
                } => {
                    // -1 is UIA_ScrollPatternNoScroll: leave that axis alone.
                    let axis = |v: f64| if v < 0.0 { -1.0 } else { v.min(100.0) };
                    pattern::<IUIAutomationScrollPattern>(
                        el,
                        UIA_ScrollPatternId,
                        "scroll",
                        &found,
                    )?
                    .SetScrollPercent(axis(horizontal), axis(vertical))
                    .map_err(failed("SetScrollPercent"))?
                }
                UiAction::ScrollIntoView => pattern::<IUIAutomationScrollItemPattern>(
                    el,
                    UIA_ScrollItemPatternId,
                    "scroll_item",
                    &found,
                )?
                .ScrollIntoView()
                .map_err(failed("ScrollIntoView"))?,
                UiAction::SetFocus => el.SetFocus().map_err(failed("SetFocus"))?,
                UiAction::ReadText => {
                    if found.supports(UiPattern::Text) {
                        let document = pattern::<IUIAutomationTextPattern>(
                            el,
                            UIA_TextPatternId,
                            "text",
                            &found,
                        )?
                        .DocumentRange()
                        .map_err(failed("DocumentRange"))?;
                        text = Some(document.GetText(-1).map_err(failed("GetText"))?.to_string());
                    }
                }
            }
        }
        Ok(ActOutcome {
            element: found,
            via: ActionVia::UiaPattern,
            text,
        })
    })
}
