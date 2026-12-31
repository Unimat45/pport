//! Writing the 8-bit value to the parallel port.

use std::io;

use tracing::debug;

/// Something that can show the port's value: the real port, or a fake one.
pub trait Output: Send {
    fn write(&mut self, value: u8) -> io::Result<()>;
}

/// No hardware: just remembers (and logs) the last value. Used for
/// development, tests and on systems without ppdev.
#[derive(Default)]
pub struct Fake {
    pub last: Option<u8>,
}

impl Output for Fake {
    fn write(&mut self, value: u8) -> io::Result<()> {
        debug!("fake port <- {value:#010b}");
        self.last = Some(value);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use ppdev::Ppdev;

#[cfg(target_os = "linux")]
mod ppdev {
    //! The kernel's ppdev interface (`/dev/parport0`). Works under Secure
    //! Boot / lockdown and without root, for members of the device's group
    //! (`lp` on most distributions).

    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    use super::Output;

    // From <linux/ppdev.h>, generic _IOC encoding (x86, ARM, RISC-V):
    // dir << 30 | size << 16 | type << 8 | nr, with type 'p'.
    const fn ioc(dir: u32, nr: u32, size: u32) -> u32 {
        (dir << 30) | (size << 16) | ((b'p' as u32) << 8) | nr
    }
    pub(crate) const PPCLAIM: u32 = ioc(0, 0x8b, 0); // _IO('p', 0x8b)
    pub(crate) const PPRELEASE: u32 = ioc(0, 0x8c, 0); // _IO('p', 0x8c)
    pub(crate) const PPWDATA: u32 = ioc(1, 0x86, 1); // _IOW('p', 0x86, unsigned char)

    pub struct Ppdev {
        file: File,
    }

    impl Ppdev {
        /// Open and claim the port.
        pub fn open(path: &Path) -> io::Result<Self> {
            let file = OpenOptions::new().read(true).write(true).open(path)?;
            let dev = Ppdev { file };
            dev.ioctl(PPCLAIM, std::ptr::null_mut())
                .map_err(|e| io::Error::new(e.kind(), format!("PPCLAIM failed: {e}")))?;
            Ok(dev)
        }

        fn ioctl(&self, request: u32, arg: *mut libc::c_void) -> io::Result<()> {
            // The request type is c_ulong on glibc and c_int on musl.
            let ret = unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, arg) };
            if ret < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }

    impl Output for Ppdev {
        fn write(&mut self, value: u8) -> io::Result<()> {
            let mut value = value;
            self.ioctl(PPWDATA, (&mut value as *mut u8).cast())
        }
    }

    impl Drop for Ppdev {
        fn drop(&mut self) {
            let _ = self.ioctl(PPRELEASE, std::ptr::null_mut());
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ioctl_numbers_match_linux_ppdev_h() {
            assert_eq!(PPCLAIM, 0x708b);
            assert_eq!(PPRELEASE, 0x708c);
            assert_eq!(PPWDATA, 0x4001_7086);
        }
    }
}
