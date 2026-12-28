//! Everything that makes this program a service of Windows.

use std::{ffi::OsString, fs, sync::mpsc, thread, time::Duration};

use klarsyn_protocol::SERVICE;
use tracing::error;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use windows::Win32::{Foundation::ERROR_SERVICE_EXISTS, UI::Shell::FOLDERID_ProgramFiles};
use windows_service::{
    define_windows_service,
    service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

use crate::{
    drive::{Error, saved_folder},
    files::{known_folder, make_locked_folder, remove_locked_folder},
    serve,
    server::RIGHTS,
};

/// Tells Windows about the service, and starts it.
pub fn install() -> Result<(), Error> {
    // The service can do everything on this computer. In a folder that other programs can write to,
    // any of them could put itself in its place
    let safe = known_folder(&FOLDERID_ProgramFiles)?;
    let program = fs::canonicalize(std::env::current_exe()?)?;
    let in_safe = program.strip_prefix(fs::canonicalize(&safe)?);
    let Ok(in_safe) = in_safe else {
        return Err(Error::NotInProgramFiles(safe));
    };
    let info = ServiceInfo {
        name: SERVICE.into(),
        display_name: "Klarsyn search".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: safe.join(in_safe),
        launch_arguments: vec!["run".into()],
        dependencies: Vec::new(),
        account_name: None, // Windows itself, because nobody else can read the file table
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP;
    let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let service = match manager.create_service(&info, access) {
        Err(error) if is(&error, ERROR_SERVICE_EXISTS.0) => {
            let service = manager.open_service(SERVICE, access)?;
            service.change_config(&info)?;
            service
        }
        made => made?,
    };
    service.set_description("Keeps a list of all file names, so Klarsyn can search them.")?;
    let again = |seconds| ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(seconds),
    };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![again(5), again(60), again(600)]),
    })?;
    // Also when it stops by itself and says that something was wrong
    service.set_failure_actions_on_non_crash_failures(true)?;
    restart(&service)
}

/// Removes everything that `install` and the service have made.
pub fn uninstall() -> Result<(), Error> {
    const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE;
    match manager(ServiceManagerAccess::CONNECT)?.open_service(SERVICE, access) {
        Err(error) if is(&error, ERROR_SERVICE_DOES_NOT_EXIST) => {}
        service => {
            let service = service?;
            stop_and_wait(&service)?;
            service.delete()?;
        }
    }
    Ok(remove_locked_folder(&saved_folder()?)?)
}

/// Also starts a running service again, because after an update the old one can still be there.
pub fn start() -> Result<(), Error> {
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP;
    restart(&manager(ServiceManagerAccess::CONNECT)?.open_service(SERVICE, access)?)
}

pub fn stop() -> Result<(), Error> {
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP;
    stop_and_wait(&manager(ServiceManagerAccess::CONNECT)?.open_service(SERVICE, access)?)
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, Error> {
    Ok(ServiceManager::local_computer(None::<&str>, access)?)
}

fn is(error: &windows_service::Error, code: u32) -> bool {
    matches!(error, windows_service::Error::Winapi(error) if error.raw_os_error() == Some(code as i32))
}

fn restart(service: &Service) -> Result<(), Error> {
    stop_and_wait(service)?;
    service.start::<&str>(&[])?;
    wait_until(service, ServiceState::Running)
}

fn stop_and_wait(service: &Service) -> Result<(), Error> {
    match service.query_status()?.current_state {
        ServiceState::Stopped => return Ok(()),
        ServiceState::StopPending => {}
        _ => {
            service.stop()?;
        }
    }
    wait_until(service, ServiceState::Stopped)
}

fn wait_until(service: &Service, state: ServiceState) -> Result<(), Error> {
    for _ in 0..150 {
        if service.query_status()?.current_state == state {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(Error::TooSlow)
}

define_windows_service!(started_by_windows, service_main);

/// Only Windows can call this, when it starts the service.
pub fn run() -> Result<(), Error> {
    Ok(service_dispatcher::start(SERVICE, started_by_windows)?)
}

fn service_main(_: Vec<OsString>) {
    let (send, stopped) = mpsc::channel();
    let control = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = send.send(()); // the second time nobody listens any more
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    // Without this Windows can't be told anything, and it gives up on the service by itself
    let Ok(windows) = service_control_handler::register(SERVICE, control) else {
        return;
    };
    let tell = |current_state, exit_code| {
        let controls = ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN;
        let _ = windows.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state,
            controls_accepted: match current_state {
                ServiceState::Running => controls,
                _ => ServiceControlAccept::empty(),
            },
            exit_code,
            checkpoint: 0,
            wait_hint: Duration::from_secs(15), // saving the index takes less than a second
            process_id: None,
        });
    };
    tell(ServiceState::Running, ServiceExitCode::NO_ERROR);
    let served = open_log().and_then(|()| {
        serve(RIGHTS, |_| {
            let _ = stopped.recv();
            tell(ServiceState::StopPending, ServiceExitCode::NO_ERROR);
        })
    });
    // With any other code than "no error" Windows starts the service again
    let exit_code = match served {
        Ok(()) => ServiceExitCode::NO_ERROR,
        Err(error) => {
            error!("The service stopped: {error}");
            ServiceExitCode::ServiceSpecific(1)
        }
    };
    tell(ServiceState::Stopped, exit_code);
}

/// The log holds numbers and error codes, and never the name of a file.
fn open_log() -> Result<(), Error> {
    let folder = saved_folder()?;
    make_locked_folder(&folder)?;
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("service")
        .filename_suffix("log")
        .max_log_files(7)
        .build(folder)
        .map_err(std::io::Error::other)?;
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_writer(file)
        .init();
    Ok(())
}
