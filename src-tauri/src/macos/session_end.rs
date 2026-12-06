//! macOS stand-in for the Windows `session_end.rs`: there is no WM_ENDSESSION
//! teardown race to guard against, so nothing is installed and a shutdown is never
//! reported as "requested".

pub fn shutdown_requested() -> bool {
    false
}

pub fn install() {}
