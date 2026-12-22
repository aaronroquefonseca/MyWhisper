use std::net::SocketAddr;

/// Use the address selected by the connected route with the listener's port.
/// The outgoing socket's local port belongs only to that connection.
pub(super) fn route_addresses(
    local: Option<SocketAddr>,
    listen_port: u16,
    fallback: &[String],
) -> Vec<String> {
    if listen_port == 0 {
        return Vec::new();
    }
    if let Some(SocketAddr::V4(local)) = local.map(canonical)
        && !local.ip().is_unspecified()
    {
        return vec![SocketAddr::new((*local.ip()).into(), listen_port).to_string()];
    }
    fallback
        .iter()
        .filter(|address| {
            address.parse::<SocketAddr>().is_ok_and(|addr| {
                addr.is_ipv4() && !addr.ip().is_unspecified() && addr.port() == listen_port
            })
        })
        .cloned()
        .collect()
}

/// An inbound connection tells us the peer's IP, never its listener port.
/// Use the observed IP only with a port the authenticated peer advertised.
pub(super) fn contact_addresses(advertised: &[String], remote: Option<&str>) -> Vec<String> {
    let mut addrs = advertised.to_vec();
    let Some(remote) = remote.and_then(|addr| addr.parse::<SocketAddr>().ok()) else {
        return addrs;
    };
    let remote = canonical(remote);
    for port in advertised
        .iter()
        .filter_map(|a| a.parse::<SocketAddr>().ok())
        .map(|a| a.port())
        .filter(|port| *port != 0)
    {
        let mut addr = remote;
        addr.set_port(port);
        let addr = addr.to_string();
        if !addrs.contains(&addr) {
            addrs.push(addr);
        }
    }
    addrs
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(addr) => addr
            .ip()
            .to_ipv4_mapped()
            .map_or(SocketAddr::V6(addr), |ip| {
                SocketAddr::new(ip.into(), addr.port())
            }),
        addr => addr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outbound_hello_uses_the_route_and_the_bound_listener_port() {
        let fallback = ["10.0.0.3:42973".to_string()];
        let route = "192.168.1.20:51825".parse().unwrap();
        assert_eq!(
            route_addresses(Some(route), 42973, &fallback),
            ["192.168.1.20:42973"]
        );
        assert_eq!(route_addresses(None, 42973, &fallback), fallback);
        let ipv6 = "[2001:db8::1]:51825".parse().unwrap();
        assert_eq!(route_addresses(Some(ipv6), 42973, &fallback), fallback);
        assert!(route_addresses(None, 42974, &fallback).is_empty());
        assert!(route_addresses(Some(route), 0, &fallback).is_empty());
    }

    #[test]
    fn a_contact_never_uses_the_inbound_source_port() {
        let advertised = ["10.0.0.9:42973".to_string()];
        let remote = Some("192.168.1.76:52686");
        assert_eq!(
            contact_addresses(&advertised, remote),
            ["10.0.0.9:42973", "192.168.1.76:42973",]
        );
        assert!(contact_addresses(&[], remote).is_empty());
        assert_eq!(contact_addresses(&advertised, None), advertised);
    }
}
