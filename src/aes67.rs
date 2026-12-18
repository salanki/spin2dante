//! Opt-in, fixed-profile stereo AES67 output. Inferno owns sample selection,
//! clock, pacing, and L24 conversion. This module only frames and sends RTP.
use std::io;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use inferno_aoip::device_server::StereoL24Output;
use socket2::SockRef;

const PORT: u16 = 5004;
const FRAMES: usize = 48;
const PAYLOAD: usize = FRAMES * 2 * 3;
const HEADER: usize = 12;
const PT: u8 = 96;
const _: () = assert!(crate::bridge::SAMPLE_RATE == 48000 && crate::bridge::CHANNELS == 2);

#[derive(Debug, clap::Args)]
pub struct Options {
    /// Also transmit stereo L24/48000 to this 239.x.x.x multicast group, UDP 5004.
    #[arg(long, value_parser = group, requires = "aes67_gmid", conflicts_with = "report_dante_subscriber")]
    aes67_group: Option<Ipv4Addr>,

    /// PTPv2 domain 0 grandmaster identity for SDP (eight hex octets separated by hyphens).
    #[arg(long, value_parser = gmid, requires = "aes67_group")]
    aes67_gmid: Option<String>,

    /// Print manual SDP and exit before opening any audio sockets.
    #[arg(long = "print-aes67-sdp", requires = "aes67_group")]
    pub print_sdp: bool,
}

fn group(value: &str) -> Result<Ipv4Addr, String> {
    let addr: Ipv4Addr = value.parse().map_err(|_| "expected an IPv4 address")?;
    if addr.octets()[0] != 239 {
        return Err("use an administratively scoped multicast group in 239.0.0.0/8".into());
    }
    Ok(addr)
}

fn gmid(value: &str) -> Result<String, String> {
    if value.split('-').count() != 8
        || !value
            .split('-')
            .all(|part| part.len() == 2 && part.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("expected a PTP grandmaster ID like 01-23-45-67-89-AB-CD-EF".into());
    }
    Ok(value.to_ascii_uppercase())
}

type Output = (StereoL24Output, Arc<AtomicUsize>);

impl Options {
    // Keep the SSRC stable across restarts. Some receivers mute on a change.
    fn ssrc(&self) -> u32 {
        crate::fnv1a64(&self.aes67_group.unwrap().octets()) as u32
    }

    pub fn sdp(&self, name: &str, ip: Ipv4Addr) -> String {
        let group = self.aes67_group.unwrap();
        let gmid = self.aes67_gmid.as_ref().unwrap();
        let name = name.replace(['\r', '\n'], " ");
        let id = self.ssrc();
        format!(
            "v=0\r\n\
                 o=- {id} 1 IN IP4 {ip}\r\n\
                 s={name}\r\n\
                 c=IN IP4 {group}/1\r\n\
                 t=0 0\r\n\
                 a=clock-domain:PTPv2 0\r\n\
                 m=audio {PORT} RTP/AVP {PT}\r\n\
                 a=rtpmap:{PT} L24/48000/2\r\n\
                 a=ptime:1\r\n\
                 a=framecount:{FRAMES}\r\n\
                 a=mediaclk:direct=0\r\n\
                 a=ts-refclk:ptp=IEEE1588-2008:{gmid}:0\r\n\
                 a=sendonly\r\n"
        )
    }

    pub fn open(&self, ip: Ipv4Addr, name: &str) -> io::Result<Option<Output>> {
        let Some(group) = self.aes67_group else {
            return Ok(None);
        };
        let socket = UdpSocket::bind((ip, 0))?;
        let sock = SockRef::from(&socket);
        sock.set_multicast_if_v4(&ip)?;
        sock.set_tos_v4(34 << 2)?;
        socket.set_multicast_ttl_v4(1)?;
        socket.connect((group, PORT))?;
        socket.set_nonblocking(true)?;
        let ssrc = self.ssrc();
        log::info!(
            "AES67 {ip} -> {group}:{PORT} SSRC={ssrc:08x}, manual SDP:\n{}",
            self.sdp(name, ip)
        );
        Ok(Some(sender(socket, ssrc, rand::random())))
    }
}

fn sender(socket: UdpSocket, ssrc: u32, mut sequence: u16) -> Output {
    let failures = Arc::new(AtomicUsize::new(0));
    let errors = failures.clone();
    let mut packet = [0; HEADER + PAYLOAD];
    packet[..2].copy_from_slice(&[0x80, PT]);
    packet[8..12].copy_from_slice(&ssrc.to_be_bytes());
    let emit = move |timestamp: u64, pcm: &[u8]| {
        packet[2..4].copy_from_slice(&sequence.to_be_bytes());
        packet[4..8].copy_from_slice(&(timestamp as u32).to_be_bytes());
        packet[HEADER..].copy_from_slice(pcm);
        // Never wait, retry or log on Inferno's realtime thread. Preserve
        // packet loss in the sequence and let the next PTP deadline stand.
        if socket.send(&packet).is_err() {
            errors.fetch_add(1, Ordering::Relaxed);
        }
        sequence = sequence.wrapping_add(1);
    };
    (Box::new(emit), failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::time::Duration;

    const GROUP: &str = "239.69.1.42";
    const GM: &str = "01-23-45-67-89-ab-cd-ef";

    fn parse(extra: &[&str]) -> Result<Options, clap::Error> {
        crate::Args::try_parse_from(
            ["spin2dante", "--url", "ws://localhost"]
                .into_iter()
                .chain(extra.iter().copied()),
        )
        .map(|a| a.aes67)
    }

    #[test]
    fn disabled_by_default_and_rejects_incomplete_or_unsafe_configuration() {
        let off = parse(&[]).unwrap();
        // Even an unbindable address must not open a socket on Dante-only zones.
        assert!(off
            .open(Ipv4Addr::new(192, 0, 2, 99), "off")
            .unwrap()
            .is_none());
        for args in [
            &["--aes67-group", GROUP][..],
            &["--aes67-gmid", GM],
            &["--print-aes67-sdp"],
            &["--aes67-group", "192.0.2.1", "--aes67-gmid", GM],
            &["--aes67-group", "224.0.0.1", "--aes67-gmid", GM],
            &["--aes67-group", "239.22.33.256", "--aes67-gmid", GM],
            &["--aes67-group", GROUP, "--aes67-gmid", "xx"],
            &[
                "--aes67-group",
                GROUP,
                "--aes67-gmid",
                GM,
                "--report-dante-subscriber",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn manual_sdp_matches_the_wire_profile_and_has_stable_identity() {
        let args = [
            "--aes67-group",
            GROUP,
            "--aes67-gmid",
            GM,
            "--print-aes67-sdp",
        ];
        let opts = parse(&args).unwrap();
        assert!(opts.print_sdp);
        let ip = Ipv4Addr::new(192, 0, 2, 2);
        let sdp = opts.sdp("Example\r\na=bad", ip);
        assert_eq!(
            sdp,
            format!(
            "v=0\r\no=- {} 1 IN IP4 192.0.2.2\r\ns=Example  a=bad\r\nc=IN IP4 239.69.1.42/1\r\n\
             t=0 0\r\na=clock-domain:PTPv2 0\r\nm=audio 5004 RTP/AVP 96\r\n\
             a=rtpmap:96 L24/48000/2\r\na=ptime:1\r\na=framecount:48\r\na=mediaclk:direct=0\r\n\
             a=ts-refclk:ptp=IEEE1588-2008:01-23-45-67-89-AB-CD-EF:0\r\na=sendonly\r\n",
             parse(&args).unwrap().ssrc())
        );
        let other = parse(&["--aes67-group", "239.69.1.43", "--aes67-gmid", GM]).unwrap();
        assert_ne!(opts.ssrc(), other.ssrc());
    }

    #[test]
    fn udp_preserves_samples_ptp_wrap_and_clock_discontinuities() {
        let rx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let tx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        tx.connect(rx.local_addr().unwrap()).unwrap();
        let (mut send, errors) = sender(tx, 0x12345678, u16::MAX);
        let base = (1u64 << 32) - 24;
        for (index, tick) in [base, base + 48, base + 96, base + 48000, base - 48000]
            .into_iter()
            .enumerate()
        {
            let mut pcm = [0; 288];
            if index != 2 {
                for (i, b) in pcm.iter_mut().enumerate() {
                    *b = (i + index) as u8;
                }
            }
            send(tick, &pcm);
            let mut buf = [0; 512];
            assert_eq!(rx.recv(&mut buf).unwrap(), 300);
            assert_eq!(&buf[..2], &[0x80, 96]);
            assert_eq!(
                u16::from_be_bytes(buf[2..4].try_into().unwrap()),
                (index as u16).wrapping_sub(1)
            );
            assert_eq!(
                u32::from_be_bytes(buf[4..8].try_into().unwrap()),
                tick as u32
            );
            assert_eq!(&buf[8..12], &[0x12, 0x34, 0x56, 0x78]);
            assert_eq!(&buf[12..300], &pcm);
        }
        assert_eq!(errors.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn socket_failure_is_counted_without_retry() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (mut send, errors) = sender(socket, 7, 0);
        send(123, &[0; 288]);
        assert_eq!(errors.load(Ordering::Relaxed), 1);
    }
}
