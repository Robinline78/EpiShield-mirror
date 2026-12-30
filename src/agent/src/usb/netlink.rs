//! "UeventSource" backed by a netlink socket.
//!
//! The kernel also sends uevents to containers, except those running in
//! their own user namespace (rootless Docker or Podman).

use super::source::UeventSource;
use super::uevent::Uevent;
use nix::errno::Errno;
use nix::sys::socket::{
    AddressFamily, MsgFlags, NetlinkAddr, SockFlag, SockProtocol, SockType, bind, recvmsg, socket,
};
use std::io::{self, IoSliceMut};
use std::os::fd::{AsRawFd, OwnedFd};
use tokio::io::unix::AsyncFd;

/// Multicast group of the kernel. Group 2 carries the messages of udevd.
const KERNEL_GROUP: u32 = 1;
/// The kernel limits the variables of a uevent to 2 KiB, plus the header.
const BUFFER_SIZE: usize = 8 * 1024;

pub struct NetlinkSource {
    socket: AsyncFd<OwnedFd>,
    buffer: Vec<u8>,
}

impl NetlinkSource {
    /// Does not require root. Must be called from a tokio runtime.
    pub fn new() -> io::Result<Self> {
        let socket = socket(
            AddressFamily::Netlink,
            SockType::Datagram,
            SockFlag::SOCK_NONBLOCK | SockFlag::SOCK_CLOEXEC,
            SockProtocol::NetlinkKObjectUEvent,
        )?;
        // Port 0: chosen by the kernel.
        bind(socket.as_raw_fd(), &NetlinkAddr::new(0, KERNEL_GROUP))?;

        // SAFETY: "OwnedFd" owns a valid descriptor, always returns the same one,
        // and only closes it when the "AsyncFd" that owns it is dropped.
        let socket = unsafe { AsyncFd::register(socket)? };
        Ok(NetlinkSource {
            socket,
            buffer: vec![0; BUFFER_SIZE],
        })
    }

    /// Next message of the socket, "None" if it is not a kernel uevent.
    async fn receive(&mut self) -> io::Result<Option<Uevent>> {
        loop {
            let mut ready = self.socket.readable().await?;
            let buffer = &mut self.buffer;
            // Err: the socket was not ready after all, wait again.
            if let Ok(result) = ready.try_io(|socket| Ok(read_uevent(socket.as_raw_fd(), buffer)?))
            {
                return result;
            }
        }
    }
}

fn read_uevent(socket: i32, buffer: &mut [u8]) -> Result<Option<Uevent>, Errno> {
    let mut parts = [IoSliceMut::new(buffer)];
    let message = recvmsg::<NetlinkAddr>(socket, &mut parts, None, MsgFlags::empty())?;

    // Port 0 is the kernel. A program could send a forged uevent to this socket.
    let from_kernel = message.address.is_some_and(|sender| sender.pid() == 0);
    let truncated = message.flags.contains(MsgFlags::MSG_TRUNC);
    let length = message.bytes;
    if !from_kernel || truncated {
        return Ok(None);
    }
    Ok(Uevent::parse(&buffer[..length]))
}

impl UeventSource for NetlinkSource {
    async fn next_uevent(&mut self) -> Option<Uevent> {
        loop {
            match self.receive().await {
                Ok(Some(uevent)) => return Some(uevent),
                Ok(None) => {}
                // The socket still works, but its queue was full.
                Err(e) if e.raw_os_error() == Some(Errno::ENOBUFS as i32) => {
                    eprintln!("USB: too many uevents at once, some were lost");
                }
                Err(e) => {
                    eprintln!("USB: cannot read uevents: {e}");
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn opens_without_root_and_waits_without_blocking() {
        let mut source = NetlinkSource::new().unwrap();
        // Real uevents may arrive meanwhile: only the call itself matters.
        let _ = timeout(Duration::from_millis(50), source.next_uevent()).await;
    }

    /// Asks the kernel to send a uevent for /dev/null, without any effect on it.
    /// Run it with: sudo -E cargo test real_uevent -- --ignored
    #[tokio::test]
    #[ignore = "requires root"]
    async fn receives_a_real_uevent() {
        let mut source = NetlinkSource::new().unwrap();
        std::fs::write("/sys/class/mem/null/uevent", "change").unwrap();

        let received = timeout(Duration::from_secs(2), async {
            loop {
                let uevent = source.next_uevent().await.unwrap();
                if uevent.devpath == "/devices/virtual/mem/null" {
                    return uevent;
                }
            }
        })
        .await
        .expect("no uevent received");
        assert_eq!(received.devname(), Some("null"));
        assert!(!received.is_disk());
    }
}
