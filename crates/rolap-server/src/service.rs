//! Running under the platform's service manager.
//!
//! systemd needs no help: it starts a normal process, watches it, and restarts
//! it — `packaging/rolap-server.service` is the whole integration. The Windows
//! Service Control Manager is different, and this module exists because of one
//! detail that no amount of documentation can work around: the SCM expects the
//! process to call `StartServiceCtrlDispatcherW` within 30 seconds and to report
//! its own state. A plain console binary registered with `sc.exe create` fails
//! with **error 1053** ("did not respond in a timely fashion") and is marked
//! failed, so a documented `sc.exe` path with nothing behind it would be a lie.
//!
//! Everything here is OS glue: it registers a handler, reports RUNNING once the
//! runtime is up, and turns the SCM's STOP into the same shutdown signal Ctrl-C
//! produces. The serving itself is [`crate::runtime::serve`], exactly as in a
//! console run — a service must never be a second, subtly different server.

use crate::config::Settings;

#[cfg(not(windows))]
pub fn run(_settings: Settings) -> anyhow::Result<()> {
    anyhow::bail!(
        "the `service` subcommand is for the Windows Service Control Manager; \
         on this platform run `rolap-server run` under systemd \
         (see packaging/rolap-server.service)"
    )
}

#[cfg(windows)]
pub use windows_impl::run;

#[cfg(windows)]
mod windows_impl {
    use super::Settings;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use tokio::sync::oneshot;
    use windows_sys::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING,
        SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    /// Must match the name `sc.exe create` registered (packaging and docs use
    /// this spelling); the SCM rejects a dispatcher whose table does not name the
    /// service it started.
    const SERVICE_NAME: &str = "rolap-server";

    /// What the SCM's service thread needs from the thread that called [`run`].
    struct Context {
        settings: Settings,
        stop: oneshot::Receiver<()>,
    }

    static CONTEXT: OnceLock<Mutex<Option<Context>>> = OnceLock::new();
    static STOP_TX: OnceLock<Mutex<Option<oneshot::Sender<()>>>> = OnceLock::new();
    static STATUS_HANDLE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    /// So an INTERROGATE answers with the state the service is actually in.
    static STATE: AtomicU32 = AtomicU32::new(SERVICE_START_PENDING);

    fn context() -> &'static Mutex<Option<Context>> {
        CONTEXT.get_or_init(|| Mutex::new(None))
    }

    fn stop_tx() -> &'static Mutex<Option<oneshot::Sender<()>>> {
        STOP_TX.get_or_init(|| Mutex::new(None))
    }

    /// A null-terminated UTF-16 copy for the Win32 calls.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Report a state to the SCM. A no-op before the handler is registered, which
    /// is what makes it safe to call from anywhere.
    fn report(state: u32, controls: u32) {
        STATE.store(state, Ordering::SeqCst);
        let handle: SERVICE_STATUS_HANDLE = STATUS_HANDLE.load(Ordering::SeqCst);
        if handle.is_null() {
            return;
        }
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: 0,
        };
        // SAFETY: `handle` came from `RegisterServiceCtrlHandlerExW` and the
        // struct is a plain repr(C) value with no pointers.
        unsafe {
            SetServiceStatus(handle, &status);
        }
    }

    /// STOP/SHUTDOWN from the SCM, and INTERROGATE from `sc.exe query`.
    ///
    /// Returning without answering a stop would make the SCM wait out its timeout
    /// and then kill the process, so the handler does the one thing it can do
    /// safely: send on the shutdown channel and report "stopping".
    unsafe extern "system" fn control_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                report(SERVICE_STOP_PENDING, 0);
                let sender = stop_tx().lock().ok().and_then(|mut slot| slot.take());
                if let Some(sender) = sender {
                    let _ = sender.send(());
                }
            }
            SERVICE_CONTROL_INTERROGATE => report(
                STATE.load(Ordering::SeqCst),
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
            ),
            _ => {}
        }
        0
    }

    /// The SCM's entry point; runs on a thread the SCM owns.
    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
        let name = wide(SERVICE_NAME);
        let handle =
            RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(control_handler), std::ptr::null());
        if handle.is_null() {
            // Nothing to report to: without a status handle the SCM is already
            // waiting out its timeout, so the only useful act is to return.
            return;
        }
        STATUS_HANDLE.store(handle, Ordering::SeqCst);
        report(SERVICE_START_PENDING, 0);

        let taken = context().lock().ok().and_then(|mut slot| slot.take());
        let Some(Context { settings, stop }) = taken else {
            // `run` sets this before dispatching; reaching here means a second
            // service_main, which the SCM never does.
            report(SERVICE_STOPPED, 0);
            return;
        };

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build();
        match runtime {
            Ok(runtime) => {
                // RUNNING before the first request is served, because the SCM
                // only waits a bounded time; a slow schema load must not look
                // like a hung start.
                report(
                    SERVICE_RUNNING,
                    SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
                );
                let result = runtime.block_on(async move {
                    crate::runtime::serve(&settings, async move {
                        // Err means the sender was dropped, i.e. the service is
                        // already going down; waiting forever would hang the SCM.
                        let _ = stop.await;
                    })
                    .await
                });
                if let Err(err) = result {
                    // Logging is initialized by `serve`, so this lands in
                    // rolap-server.log.<date> — the SCM's own event log entry only
                    // says "the service stopped".
                    tracing::error!(target: "service", %err, "service stopped with an error");
                }
            }
            Err(err) => {
                tracing::error!(target: "service", %err, "cannot build the async runtime");
            }
        }

        report(SERVICE_STOPPED, 0);
    }

    /// Run under the SCM. Must be called from the process's main thread.
    pub fn run(settings: Settings) -> anyhow::Result<()> {
        let (sender, receiver) = oneshot::channel();
        if let Ok(mut slot) = stop_tx().lock() {
            *slot = Some(sender);
        }
        if let Ok(mut slot) = context().lock() {
            *slot = Some(Context {
                settings,
                stop: receiver,
            });
        }

        let name = wide(SERVICE_NAME);
        // The table is null-terminated, and `name` outlives the call below.
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name.as_ptr() as *mut u16,
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: std::ptr::null_mut(),
                lpServiceProc: None,
            },
        ];

        // SAFETY: `table` is a valid, null-terminated array that lives for the
        // duration of the call, and `name` is not freed while it runs.
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            anyhow::bail!(
                "cannot connect to the Windows Service Control Manager ({err}). \
                 This subcommand is started by `sc.exe start rolap-server`, not from \
                 a console; use `rolap-server run` for a console run"
            );
        }
        Ok(())
    }
}
