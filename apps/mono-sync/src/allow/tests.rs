use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

#[test]
fn networks_of_both_families_match_their_addresses_and_nothing_else() {
    let lan = Net::parse("192.168.10.0/24").unwrap();
    assert_eq!(lan.to_string(), "192.168.10.0/24");
    assert!(lan.contains(ip("192.168.10.77")));
    assert!(!lan.contains(ip("192.168.11.1")));
    assert!(
        lan.contains(ip("::ffff:192.168.10.5")),
        "an IPv4 address seen on a dual stack socket"
    );
    let one = Net::parse(" 10.1.2.3 ").unwrap();
    assert_eq!(one.to_string(), "10.1.2.3/32");
    assert!(one.contains(ip("10.1.2.3")) && !one.contains(ip("10.1.2.4")));
    let v6 = Net::parse("fd00:ab::/32").unwrap();
    assert_eq!(v6.to_string(), "fd00:ab::/32");
    assert!(v6.contains(ip("fd00:ab:1::9")));
    assert!(!v6.contains(ip("fd00:ac::1")));
    assert!(!v6.contains(ip("10.1.2.3")), "families never mix");
    let host = Net::parse("192.168.10.99/24").unwrap();
    assert_eq!(host.to_string(), "192.168.10.0/24", "host bits are dropped");
    assert!(Net::parse("0.0.0.0/0").unwrap().contains(ip("8.8.8.8")));
    for bad in [
        "",
        "10.0.0.0/33",
        "fd00::/129",
        "example.org",
        "10.0.0/8",
        "10.0.0.0/x",
    ] {
        assert!(Net::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_empty_list_admits_everyone_and_a_list_only_its_networks() {
    assert!(admits(&[], ip("203.0.113.9")));
    let nets = [Net::parse("127.0.0.1").unwrap(), Net::parse("::1").unwrap()];
    assert!(admits(&nets, ip("127.0.0.1")));
    assert!(admits(&nets, ip("::1")));
    assert!(!admits(&nets, ip("127.0.0.2")));
}
