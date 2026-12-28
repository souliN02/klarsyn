//! Finding the search service, and starting it when it isn't running.

use std::{io, os::windows::io::AsRawHandle, path::Path};

use klarsyn_protocol::SERVICE;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use windows::Win32::{Foundation::HANDLE, System::Pipes::GetNamedPipeServerProcessId};
use windows_service::{
    service::ServiceAccess,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

use crate::shell::run_as_admin;

/// Opens the pipe of the search service. Any program can make a pipe with this name while the
/// service isn't running, so with `check` the other side must be the service that Windows knows.
pub fn connect_to_service(pipe: &str, check: bool) -> io::Result<NamedPipeClient> {
    // By default the other side can see who we are, but can't do anything in our name
    let pipe = ClientOptions::new().open(pipe)?;
    if check && service_process()? != Some(server_process(&pipe)?) {
        let reason = "another program pretends to be the search service";
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, reason));
    }
    Ok(pipe)
}

fn server_process(pipe: &NamedPipeClient) -> io::Result<u32> {
    let mut process = 0;
    // SAFETY: the pipe is open, and `process` is ours to fill in.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut process)? };
    Ok(process)
}

/// The process of the installed service, or `None` when it isn't running.
fn service_process() -> io::Result<Option<u32>> {
    let status = || {
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?
            .open_service(SERVICE, ServiceAccess::QUERY_STATUS)?
            .query_status()
    };
    match status() {
        Ok(status) => Ok(status.process_id),
        Err(windows_service::Error::Winapi(error)) => Err(error),
        Err(other) => Err(io::Error::other(other)),
    }
}

/// Starts the service, or starts it again when an older one is still running. Windows asks for
/// admin rights first, and this waits until the service runs.
pub fn start_service(program: &Path) -> io::Result<()> {
    run_as_admin(program, "start")
}

#[cfg(test)]
mod tests {
    use tokio::net::windows::named_pipe::ServerOptions;

    use super::*;

    #[tokio::test]
    async fn a_program_that_pretends_to_be_the_service_is_refused() {
        let name = format!(r"\\.\pipe\klarsyn-test-{}-fake", std::process::id());
        let missing = connect_to_service(&name, true).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);

        let _fake = ServerOptions::new().create(&name).unwrap();
        // Either Windows doesn't know the service, or it is another process
        assert!(connect_to_service(&name, true).is_err());
        let _next = ServerOptions::new().create(&name).unwrap();
        let pipe = connect_to_service(&name, false).unwrap();
        assert_eq!(server_process(&pipe).unwrap(), std::process::id());
    }
}
