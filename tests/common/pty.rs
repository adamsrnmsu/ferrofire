//! Ptys that the child processes of other tests do not inherit. `openpty` and `SerialStream::pair` set no `O_CLOEXEC`, so
//! a child spawned by any test of the binary kept the master open, and the line never went away (ferrofire-p1f4).

use std::fs::File;
use std::os::fd::AsRawFd;

/// The master, the slave and the slave's path. std opens both with `O_CLOEXEC`, so there is no gap for a fork.
pub fn open() -> (File, File, String) {
    static PTSNAME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let open = |path: &str| {
        use std::os::unix::fs::OpenOptionsExt;
        let mut o = File::options();
        o.read(true).write(true).custom_flags(libc::O_NOCTTY);
        o.open(path).unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let master = open("/dev/ptmx");
    let fd = master.as_raw_fd();
    let path = {
        let _one = PTSNAME.lock().unwrap(); // `ptsname` returns a static buffer
        unsafe {
            assert_eq!((libc::grantpt(fd), libc::unlockpt(fd)), (0, 0));
            let name = libc::ptsname(fd);
            assert!(!name.is_null(), "ptsname");
            std::ffi::CStr::from_ptr(name).to_str().unwrap().to_owned()
        }
    };
    let slave = open(&path);
    (master, slave, path)
}

/// `open` for a serial line: the master as a tokio stream, the slave raw and only held open.
#[cfg(feature = "proto-serial")]
pub fn serial() -> (tokio_serial::SerialStream, File, String) {
    use std::os::fd::{FromRawFd, IntoRawFd};
    let (master, slave, path) = open();
    unsafe {
        let mut t = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(slave.as_raw_fd(), &mut t), 0);
        libc::cfmakeraw(&mut t);
        assert_eq!(libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &t), 0);
    }
    let mut port = unsafe { serialport::TTYPort::from_raw_fd(master.into_raw_fd()) };
    // `from_raw_fd` takes the line for itself (TIOCEXCL), which would keep the device under test out. The result is of the
    // lock on `/dev/ptmx`, which all masters share: it does not matter.
    let _ = port.set_exclusive(false);
    let master = tokio_serial::SerialStream::try_from(port).expect("pty master");
    (master, slave, path)
}
