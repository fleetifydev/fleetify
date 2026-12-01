//! Which network addresses a fetch steered by outside input may reach. The
//! backend's plugin icon fetcher and the reverse-engineering sidecar's
//! `fetch_url` both take URLs from third parties (a manifest, a page the
//! agent reads), so both hold the same line: [`is_public_ip`] by default,
//! and never [`is_link_local_or_metadata`], where cloud metadata services
//! answer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// False for every address a public host could not legitimately resolve to.
/// Third-party input must not be able to steer a fetch at the user's own
/// machine or network.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let this_network = o[0] == 0; // 0.0.0.0/8, incl. 0.0.0.0
            let cgnat = o[0] == 100 && (o[1] & 0xc0) == 64; // 100.64.0.0/10
            let ietf_protocol = o[..3] == [192, 0, 0]; // 192.0.0.0/24
            let benchmarking = o[0] == 198 && (o[1] & 0xfe) == 18; // 198.18.0.0/15
            let reserved = o[0] >= 240; // 240.0.0.0/4, incl. 255.255.255.255
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_documentation()
                || this_network
                || cgnat
                || ietf_protocol
                || benchmarking
                || reserved)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() {
                return false;
            }
            // An address that carries an IPv4 one can end up at that IPv4
            // address, so the IPv4 address decides.
            if let Some(v4) = embedded_ipv4(v6) {
                return is_public_ip(IpAddr::V4(v4));
            }
            // Only global unicast can be a public host. Multicast, fc00::/7,
            // fe80::/10, fec0::/10 and every other special block fall
            // outside 2000::/3. Inside it, 2001::/23 and the documentation
            // ranges 2001:db8::/32 and 3fff::/20 are carved out.
            let s = v6.segments();
            let global_unicast = (s[0] & 0xe000) == 0x2000; // 2000::/3
            let ietf = s[0] == 0x2001 && s[1] < 0x0200; // 2001::/23
            let docs = (s[0] == 0x2001 && s[1] == 0x0db8) || (s[0] == 0x3fff && s[1] < 0x1000);
            global_unicast && !ietf && !docs
        }
    }
}

/// The IPv4 address inside an IPv4-compatible (`::a.b.c.d`), IPv4-mapped
/// (`::ffff:a.b.c.d`), 6to4 (`2002:aabb:ccdd::/48`) or NAT64
/// (`64:ff9b::a.b.c.d`) address.
pub fn embedded_ipv4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    match v6.segments() {
        [0x2002, hi, lo, ..] => Some(v4(hi, lo)),
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => Some(v4(hi, lo)),
        // The IPv4-compatible and the IPv4-mapped forms.
        _ => v6.to_ipv4(),
    }
}

/// Alibaba Cloud's and Oracle Cloud's metadata services, which answer
/// outside the link-local range.
const METADATA_V4: [Ipv4Addr; 2] = [
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(192, 0, 0, 192),
];

/// True for link-local addresses (169.254.0.0/16, fe80::/10), for the cloud
/// metadata addresses outside that range (AWS's `fd00:ec2::254`, Alibaba's
/// `100.100.100.200`, Oracle's `192.0.0.192`), and for an IPv6 address that
/// carries one of those IPv4 ones. Metadata services answer there, so a
/// fetch steered by outside input never goes there, not even where local
/// addresses are otherwise allowed.
pub fn is_link_local_or_metadata(ip: IpAddr) -> bool {
    let v4_never = |v4: Ipv4Addr| v4.is_link_local() || METADATA_V4.contains(&v4);
    match ip {
        IpAddr::V4(v4) => v4_never(v4),
        IpAddr::V6(v6) => {
            let aws_metadata = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);
            (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6 == aws_metadata
                || embedded_ipv4(v6).is_some_and(v4_never)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_public_ip_rejects_local_and_private_ranges() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                !is_public_ip(bad.parse().unwrap()),
                "{bad} should not be public"
            );
        }
        for ok in ["1.1.1.1", "104.26.12.30", "2606:4700::1111"] {
            assert!(is_public_ip(ok.parse().unwrap()), "{ok} should be public");
        }
    }

    #[test]
    fn is_public_ip_rejects_reserved_and_embedded_private_ranges() {
        for ip in [
            "0.1.2.3",
            "100.64.0.1",
            "192.0.0.8",
            "198.18.0.1",
            "198.19.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "::127.0.0.1",
            "2002:7f00:1::1",
            "64:ff9b::a00:1",
            "fec0::1",
        ] {
            assert!(!is_public_ip(ip.parse().unwrap()), "{ip} must be rejected");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public_ip(ip.parse().unwrap()), "{ip} must be allowed");
        }
    }

    #[test]
    fn is_public_ip_judges_an_embedded_ipv4_by_that_address() {
        // Each form once around public 8.8.10.0 and once around private
        // 10.0.0.1. The halves differ in class, so reading the wrong
        // segments flips the verdict.
        for (allowed, rejected) in [
            ("::8.8.10.0", "::10.0.0.1"),
            ("::ffff:8.8.10.0", "::ffff:10.0.0.1"),
            ("2002:808:a00::1", "2002:a00:1::1"),
            ("64:ff9b::808:a00", "64:ff9b::a00:1"),
        ] {
            assert!(
                is_public_ip(allowed.parse().unwrap()),
                "{allowed} must be allowed"
            );
            assert!(
                !is_public_ip(rejected.parse().unwrap()),
                "{rejected} must be rejected"
            );
        }
    }

    #[test]
    fn is_public_ip_treats_only_global_unicast_ipv6_as_public() {
        // Special-purpose IPv6 beyond the embedded-IPv4 forms: local-use and
        // out-of-/96 NAT64, SIIT, discard-only, 2001::/23 (Teredo,
        // benchmarking), documentation and SRv6.
        let rejected = [
            "64:ff9b:1::a00:1",
            "64:ff9b::1:a00:1",
            "::ffff:0:a00:1",
            "100::1",
            "100:0:0:1::1",
            "2001::1",
            "2001:2::1",
            "2001:db8::1",
            "3fff::1",
            "5f00::1",
        ];
        let judged_public: Vec<&str> = rejected
            .into_iter()
            .filter(|ip| is_public_ip(ip.parse().unwrap()))
            .collect();
        assert!(
            judged_public.is_empty(),
            "must be rejected: {judged_public:?}"
        );
        // 2001:4860:: sits just past 2001::/23: carving out the special
        // ranges must not swallow their public neighbours.
        for ip in ["2a00:1450::1", "2001:4860:4860::8888"] {
            assert!(is_public_ip(ip.parse().unwrap()), "{ip} must be allowed");
        }
    }

    /// Every cloud metadata address: link-local, AWS's IPv6 one, Alibaba's
    /// `100.100.100.200` and Oracle's `192.0.0.192`, in IPv6 forms too.
    #[test]
    fn metadata_addresses_are_never_fetched() {
        for ip in [
            "169.254.169.254",
            "fe80::1",
            "fd00:ec2::254",
            "100.100.100.200",
            "192.0.0.192",
            "::ffff:100.100.100.200",
            "::ffff:192.0.0.192",
            "64:ff9b::6464:64c8",
        ] {
            assert!(
                is_link_local_or_metadata(ip.parse().unwrap()),
                "{ip} must never be fetched"
            );
        }
        for ip in [
            "100.100.100.201",
            "192.0.0.191",
            "127.0.0.1",
            "10.0.0.1",
            "8.8.8.8",
        ] {
            assert!(
                !is_link_local_or_metadata(ip.parse().unwrap()),
                "{ip} isn't"
            );
        }
    }

    #[test]
    fn link_local_addresses_are_never_fetched() {
        for ip in [
            "169.254.169.254",
            "169.254.0.1",
            "fe80::1",
            "febf::1",
            "fd00:ec2::254",
            "::ffff:169.254.169.254",
            "2002:a9fe:a9fe::1",
        ] {
            assert!(
                is_link_local_or_metadata(ip.parse().unwrap()),
                "{ip} is link-local"
            );
        }
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "8.8.8.8",
            "::1",
            "fc00::1",
            "fec0::1",
            "fd00:ec2::253",
        ] {
            assert!(
                !is_link_local_or_metadata(ip.parse().unwrap()),
                "{ip} isn't"
            );
        }
    }
}
