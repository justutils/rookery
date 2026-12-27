//! Links to the web pages of the guests.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream;
use reqwest::{Client, StatusCode, Url, redirect};

use crate::guests::{Link, Network};

const MOST: usize = 10;
/// Where web pages are often found.
const PORTS: [u16; 12] = [
    80, 443, 3000, 5000, 8000, 8080, 8081, 8096, 8123, 8443, 9000, 9090,
];
const WAIT: Duration = Duration::from_secs(2);

pub fn check_links(links: &[Link]) -> Result<(), &'static str> {
    if links.len() > MOST {
        return Err("A guest can have up to 10 links");
    }
    links.iter().try_for_each(check_link)
}

/// An address is empty, `:PORT`, `/PATH`, `:PORT/PATH` or complete.
pub fn check_link(Link { name, address }: &Link) -> Result<(), &'static str> {
    let length = name.chars().count();
    if name.trim() != name || !(1..=40).contains(&length) || name.chars().any(char::is_control) {
        return Err("The name of a link can have 1 to 40 characters");
    }
    if is_address(address) {
        Ok(())
    } else {
        Err("The address of a link is not valid")
    }
}

fn is_address(address: &str) -> bool {
    let odd = |c: char| c.is_whitespace() || c.is_control() || c == '\\';
    if address.len() > 200 || address.contains(odd) {
        return false;
    }
    let lower = address.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let url = Url::parse(address);
        return url.is_ok_and(|url| {
            url.has_host() && url.username().is_empty() && url.password().is_none()
        });
    }
    let path = match address.strip_prefix(':') {
        Some(rest) => {
            let (port, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let digits = port.bytes().all(|byte| byte.is_ascii_digit());
            if !digits || !port.parse::<u16>().is_ok_and(|port| port > 0) {
                return false;
            }
            path
        }
        None => address,
    };
    path.is_empty() || (path.starts_with('/') && !path.starts_with("//"))
}

/// The address that a link without one takes: the page does the same.
pub fn first_address(networks: &[Network]) -> Option<IpAddr> {
    let outside = networks.iter().filter(|network| !network.inside);
    let addresses = outside.flat_map(|network| &network.addresses);
    let mut ips: Vec<IpAddr> = addresses.map(|address| address.ip).collect();
    ips.sort_by_key(IpAddr::is_ipv6);
    ips.into_iter().next()
}

/// Tries the usual ports and proposes what answers. The names are left to the user.
pub async fn suggest(address: IpAddr) -> Vec<Link> {
    suggest_on(address, &PORTS).await
}

pub async fn suggest_on(address: IpAddr, ports: &[u16]) -> Vec<Link> {
    // It asks for one page and sends nothing, so a certificate that nobody signed is no danger.
    let client = Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(WAIT)
        .build();
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            tracing::error!("cannot look for web pages: {error}");
            return Vec::new();
        }
    };
    let tries = ports.iter().map(|&port| find(&client, address, port));
    let tries: Vec<_> = tries.collect();
    let found = stream::iter(tries).buffered(PORTS.len());
    found.filter_map(|link| async { link }).collect().await
}

async fn find(client: &Client, address: IpAddr, port: u16) -> Option<Link> {
    let host = SocketAddr::new(address, port);
    let status = |scheme: &'static str| async move {
        let request = client.get(format!("{scheme}://{host}/"));
        request.send().await.ok().map(|answer| answer.status())
    };
    // The two together, so a port that does not answer takes no longer.
    let (plain, secure) = tokio::join!(status("http"), status("https"));
    let address = match (plain, secure) {
        // A secure page often answers to a plain request only to refuse it.
        (_, Some(_)) => format!("https://{host}"),
        (Some(StatusCode::BAD_REQUEST) | None, None) => return None,
        (Some(_), None) if port == 80 => String::new(),
        (Some(_), None) => format!(":{port}"),
    };
    Some(Link {
        name: String::new(),
        address,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(address: &str) -> Link {
        Link {
            name: "Page".into(),
            address: address.into(),
        }
    }

    #[test]
    fn only_web_addresses() {
        for good in [
            "",
            ":8123",
            "/admin",
            ":8080/a?b=c#d",
            "http://192.0.2.20",
            "https://host.example/x",
            "HTTPS://[2001:db8::1]:8443/",
        ] {
            assert_eq!(check_link(&link(good)), Ok(()), "{good}");
        }
        let long = format!("/{}", "a".repeat(200));
        for bad in [
            "javascript:alert(1)",
            "data:text/html,x",
            "//host.example",
            "http://user@host.example",
            "http://user:word@host.example",
            "http://",
            ":0",
            ":65536",
            ":+80",
            ":",
            ":80x",
            "host.example",
            " /a",
            "/a b",
            "/a\\b",
            "\\\\host",
            ":80//x",
            "ftp://host.example",
            "java\nscript:",
            &long,
        ] {
            assert!(check_link(&link(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_have_limits() {
        for name in ["", " a", "a\nb", &"a".repeat(41)] {
            let link = Link {
                name: name.into(),
                address: String::new(),
            };
            assert!(check_link(&link).is_err(), "{name}");
        }
        assert!(check_links(&vec![link(""); 10]).is_ok());
        assert!(check_links(&vec![link(""); 11]).is_err());
    }
}
