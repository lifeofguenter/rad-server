//! Host names of viewer addresses, remembered for a while.

use std::net::IpAddr;
use std::time::Duration;

use moka::future::Cache;

const PATIENCE: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub struct HostNames(Cache<IpAddr, String>);

impl Default for HostNames {
    fn default() -> Self {
        let cache = Cache::builder().max_capacity(100_000).time_to_live(Duration::from_secs(3600));
        Self(cache.build())
    }
}

impl HostNames {
    /// Empty if the address has no name. An ad does not wait long for a slow name server: the
    /// answer is then there for the next request.
    pub async fn lookup(&self, ip: IpAddr) -> String {
        self.lookup_with(ip, |ip| dns_lookup::lookup_addr(&ip).ok()).await
    }

    async fn lookup_with(
        &self,
        ip: IpAddr,
        ask: impl FnOnce(IpAddr) -> Option<String> + Send + 'static,
    ) -> String {
        let cache = self.0.clone();
        let lookup = tokio::spawn(async move {
            let name = async move {
                let name = tokio::task::spawn_blocking(move || ask(ip)).await.ok().flatten();
                name.filter(|name| *name != ip.to_string()).unwrap_or_default()
            };
            cache.get_with(ip, name).await
        });
        let answer = tokio::time::timeout(PATIENCE, lookup).await;
        answer.ok().and_then(Result::ok).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[tokio::test]
    async fn name_servers_are_asked_once_per_address() {
        let names = HostNames::default();
        let asked = Arc::new(AtomicU32::new(0));
        let look_up = async |ip: &str, name: Option<&str>| {
            let (asked, name) = (asked.clone(), name.map(str::to_owned));
            let ask = move |_| {
                asked.fetch_add(1, Ordering::SeqCst);
                name
            };
            names.lookup_with(ip.parse().unwrap(), ask).await
        };
        for _ in 0..3 {
            assert_eq!(look_up("192.0.2.1", Some("host.example")).await, "host.example");
            assert_eq!(look_up("192.0.2.2", Some("192.0.2.2")).await, "", "not a name");
            assert_eq!(look_up("192.0.2.3", None).await, "");
        }
        assert_eq!(asked.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn an_address_without_a_name_has_none() {
        // 192.0.2.0/24 is for documentation and has no names, whether the name server answers in
        // time or not.
        let names = HostNames::default();
        assert_eq!(names.lookup("192.0.2.1".parse().unwrap()).await, "");
    }
}
