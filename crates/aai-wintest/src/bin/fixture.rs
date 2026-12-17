//! Test fixture: a tiny native Win32 application used as the system under
//! test by `aai-wintest`'s own end-to-end tests.
//!
//! The window contains an edit box (control id 101), a "Copy" button (102), an
//! "Uppercase" checkbox (103) and a result label (104). Pressing the button
//! copies the edit box text to the label (upper-cased when the box is ticked)
//! and appends a line to the log file.
//!
//! Flags:
//!   --log <path>           append log lines to this file
//!   --title <text>         window title (default "AAI WinTest Fixture")
//!   --pos <x>,<y>          window position (default: bottom-right of the work area)
//!   --no-taskbar           tool window: no taskbar button
//!   --log-error            also log an ERROR line on every button press
//!   --crash-on-click       exit abruptly with code 3 on button press
//!   --spawn-child          start an idle child process (same exe, --idle-child)
//!   --idle-child           no window; sleep, then exit
//!   --max-lifetime-secs N  exit on its own after N seconds (default 120)
//!
//! The window is shown without activation so it never takes focus from the
//! person using the machine.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("aai-wintest-fixture is a Win32 application and only runs on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(app::run());
}

#[cfg(windows)]
mod app {
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, DEFAULT_GUI_FONT, GetStockObject, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        BM_GETCHECK, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW,
        DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, GetMessageW, GetWindowTextW, HMENU,
        IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SPI_GETWORKAREA,
        SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetTimer,
        SetWindowTextW, ShowWindow, SystemParametersInfoW, TranslateMessage, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WM_TIMER, WNDCLASSW, WS_BORDER,
        WS_CAPTION, WS_CHILD, WS_EX_TOOLWINDOW, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    const ID_EDIT: isize = 101;
    const ID_BUTTON: isize = 102;
    const ID_CHECK: isize = 103;
    const ID_LABEL: isize = 104;
    const LIFETIME_TIMER: usize = 1;
    const WIDTH: i32 = 380;
    const HEIGHT: i32 = 210;

    #[derive(Debug, Default)]
    struct Config {
        log: Option<PathBuf>,
        title: Option<String>,
        pos: Option<(i32, i32)>,
        no_taskbar: bool,
        log_error: bool,
        crash_on_click: bool,
        spawn_child: bool,
        idle_child: bool,
        max_lifetime_secs: u32,
    }

    static CONFIG: OnceLock<Config> = OnceLock::new();
    static EDIT: AtomicIsize = AtomicIsize::new(0);
    static CHECK: AtomicIsize = AtomicIsize::new(0);
    static LABEL: AtomicIsize = AtomicIsize::new(0);

    fn config() -> &'static Config {
        CONFIG.get_or_init(Config::default)
    }

    fn parse_args() -> Result<Config, String> {
        let mut c = Config {
            max_lifetime_secs: 120,
            ..Config::default()
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
            match arg.as_str() {
                "--log" => c.log = Some(PathBuf::from(value("--log")?)),
                "--title" => c.title = Some(value("--title")?),
                "--pos" => {
                    let v = value("--pos")?;
                    let parsed = v
                        .split_once(',')
                        .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
                    c.pos = Some(parsed.ok_or_else(|| format!("--pos wants x,y but got {v:?}"))?);
                }
                "--max-lifetime-secs" => {
                    let v = value("--max-lifetime-secs")?;
                    c.max_lifetime_secs = v
                        .parse()
                        .map_err(|_| format!("bad --max-lifetime-secs {v:?}"))?;
                }
                "--no-taskbar" => c.no_taskbar = true,
                "--log-error" => c.log_error = true,
                "--crash-on-click" => c.crash_on_click = true,
                "--spawn-child" => c.spawn_child = true,
                "--idle-child" => c.idle_child = true,
                other => return Err(format!("unknown argument {other:?}")),
            }
        }
        Ok(c)
    }

    /// Append one timestamped line to the log file. A fixture that cannot log
    /// is useless to the tests, so failure ends the process loudly.
    fn log(level: &str, message: &str) {
        let Some(path) = &config().log else { return };
        let line = format!(
            "{} {level} {message}\n",
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        );
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            eprintln!("fixture: cannot write log {}: {e}", path.display());
            std::process::exit(4);
        }
    }

    fn window(slot: &AtomicIsize) -> HWND {
        HWND(slot.load(Ordering::SeqCst) as *mut core::ffi::c_void)
    }

    fn on_copy() {
        let mut buffer = [0u16; 1024];
        // SAFETY: the handles are this process's own child windows and the
        // buffer is valid for writes for the calls.
        let (len, checked) = unsafe {
            let len = GetWindowTextW(window(&EDIT), &mut buffer).max(0) as usize;
            let checked = SendMessageW(window(&CHECK), BM_GETCHECK, None, None).0 == 1;
            (len, checked)
        };
        let mut text = String::from_utf16_lossy(&buffer[..len]);
        if checked {
            text = text.to_uppercase();
        }
        log("INFO", &format!("copied: {text}"));
        if config().log_error {
            log("ERROR", "simulated failure while copying");
        }
        if config().crash_on_click {
            log("FATAL", "crash requested by --crash-on-click");
            std::process::exit(3);
        }
        // SAFETY: own child window; the string outlives the call.
        if let Err(e) = unsafe { SetWindowTextW(window(&LABEL), &HSTRING::from(text)) } {
            log("ERROR", &format!("SetWindowText failed: {e}"));
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_COMMAND => {
                let (id, notification) = ((wparam.0 & 0xFFFF) as isize, (wparam.0 >> 16) & 0xFFFF);
                if id == ID_BUTTON && notification == 0 {
                    on_copy();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == LIFETIME_TIMER => {
                log("INFO", "maximum lifetime reached; closing");
                // SAFETY: destroys this thread's own window.
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_CLOSE => {
                log("INFO", "close requested");
                // SAFETY: destroys this thread's own window.
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: plain call that ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: forwards the unmodified message to the default procedure.
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn child(
        parent: HWND,
        instance: HINSTANCE,
        class: PCWSTR,
        text: PCWSTR,
        style: u32,
        id: isize,
        rect: (i32, i32, i32, i32),
    ) -> windows::core::Result<HWND> {
        // SAFETY: class and text are valid static wide strings; the parent is
        // the window being built on this thread. The control id travels in
        // the HMENU parameter, as Win32 specifies for child windows.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                text,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                Some(parent),
                Some(HMENU(id as *mut core::ffi::c_void)),
                Some(instance),
                None,
            )?;
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            Ok(hwnd)
        }
    }

    fn default_position() -> (i32, i32) {
        let mut work = RECT::default();
        // SAFETY: `work` is a RECT valid for writes, as SPI_GETWORKAREA requires.
        let known = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        match known {
            Ok(()) => (
                (work.right - WIDTH - 24).max(0),
                (work.bottom - HEIGHT - 24).max(0),
            ),
            Err(_) => (40, 40),
        }
    }

    fn create_ui() -> windows::core::Result<()> {
        let c = config();
        // SAFETY (whole function): standard window-class registration and
        // window creation on this thread with valid static strings.
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
        let class_name = w!("AaiWintestFixture");
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class_name,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut core::ffi::c_void),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let title = HSTRING::from(c.title.as_deref().unwrap_or("AAI WinTest Fixture"));
        let (x, y) = c.pos.unwrap_or_else(default_position);
        let ex_style = if c.no_taskbar {
            WS_EX_TOOLWINDOW
        } else {
            WINDOW_EX_STYLE(0)
        };
        let main = unsafe {
            CreateWindowExW(
                ex_style,
                class_name,
                &title,
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                x,
                y,
                WIDTH,
                HEIGHT,
                None,
                None,
                Some(instance),
                None,
            )
        }?;
        child(
            main,
            instance,
            w!("STATIC"),
            w!("Input:"),
            0,
            100,
            (14, 18, 50, 20),
        )?;
        let edit = child(
            main,
            instance,
            w!("EDIT"),
            w!(""),
            (WS_BORDER | WS_TABSTOP).0 | ES_AUTOHSCROLL as u32,
            ID_EDIT,
            (70, 14, 280, 24),
        )?;
        child(
            main,
            instance,
            w!("BUTTON"),
            w!("Copy"),
            WS_TABSTOP.0 | BS_PUSHBUTTON as u32,
            ID_BUTTON,
            (14, 52, 100, 28),
        )?;
        let check = child(
            main,
            instance,
            w!("BUTTON"),
            w!("Uppercase"),
            WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32,
            ID_CHECK,
            (130, 54, 140, 24),
        )?;
        let label = child(
            main,
            instance,
            w!("STATIC"),
            w!("(nothing copied yet)"),
            0,
            ID_LABEL,
            (14, 98, 336, 20),
        )?;
        EDIT.store(edit.0 as isize, Ordering::SeqCst);
        CHECK.store(check.0 as isize, Ordering::SeqCst);
        LABEL.store(label.0 as isize, Ordering::SeqCst);
        unsafe {
            SetTimer(
                Some(main),
                LIFETIME_TIMER,
                c.max_lifetime_secs.saturating_mul(1000),
                None,
            );
            // Shown without activation: the fixture must not take focus.
            let _ = ShowWindow(main, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    pub fn run() -> i32 {
        let parsed = match parse_args() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("fixture: {e}");
                return 2;
            }
        };
        let c = CONFIG.get_or_init(|| parsed);
        if c.idle_child {
            std::thread::sleep(std::time::Duration::from_secs(u64::from(
                c.max_lifetime_secs,
            )));
            return 0;
        }
        if c.spawn_child {
            let spawned = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .args([
                        "--idle-child",
                        "--max-lifetime-secs",
                        &c.max_lifetime_secs.to_string(),
                    ])
                    .spawn()
            });
            match spawned {
                Ok(child) => log("INFO", &format!("spawned idle child pid {}", child.id())),
                Err(e) => {
                    eprintln!("fixture: cannot spawn child: {e}");
                    return 5;
                }
            }
        }
        if let Err(e) = create_ui() {
            eprintln!("fixture: cannot create window: {e}");
            return 6;
        }
        log("INFO", "fixture started");
        println!("fixture ready pid={}", std::process::id());
        eprintln!("fixture diagnostics go to stderr");
        let _flushed = std::io::stdout().flush();

        let mut message = MSG::default();
        // SAFETY: standard message loop for the window created on this thread;
        // `message` is valid for writes. GetMessage returns 0 on WM_QUIT and
        // -1 on error, both of which end the loop.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        log("INFO", "fixture exiting");
        0
    }
}
