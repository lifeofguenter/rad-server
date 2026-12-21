//! Host names of viewer addresses, remembered for a while.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use moka::future::Cache;
use tokio::sync::Semaphore;

/// How long a request waits for the name of an address. Revive waits as long as the name server
/// takes (`MAX_remotehostReverseLookup`): rules about host names, and the hosts whose views are not
/// counted, depend on it. Each address waits once, as its answer is remembered.
const PATIENCE: Duration = Duration::from_secs(5);
/// Lookups that may run at once. Each one takes a thread while it waits for the name server, from
/// the threads that the rest of the server shares.
const MOST_LOOKUPS: usize = 64;

#[derive(Clone)]
pub struct HostNames {
    names: Cache<IpAddr, String>,
    lookups: Arc<Semaphore>,
}

impl Default for HostNames {
    fn default() -> Self {
        let cache = Cache::builder().max_capacity(100_000).time_to_live(Duration::from_secs(3600));
        Self { names: cache.build(), lookups: Arc::new(Semaphore::new(MOST_LOOKUPS)) }
    }
}

impl HostNames {
    /// Empty if the address has no name, or if its name server is too slow. Then the answer is
    /// there for the next request.
    pub async fn lookup(&self, ip: IpAddr) -> String {
        self.lookup_with(ip, |ip| dns_lookup::lookup_addr(&ip).ok()).await
    }

    async fn lookup_with(
        &self,
        ip: IpAddr,
        ask: impl FnOnce(IpAddr) -> Option<String> + Send + 'static,
    ) -> String {
        let (names, lookups) = (self.names.clone(), self.lookups.clone());
        let lookup = tokio::spawn(async move {
            let name = async move {
                // While name servers are slow for many addresses, others go without a name rather
                // than without a thread. That is not remembered.
                let permit = lookups.try_acquire_owned()?;
                let asked = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    ask(ip)
                });
                let name = asked.await.ok().flatten();
                Ok::<_, tokio::sync::TryAcquireError>(
                    name.filter(|name| *name != ip.to_string()).unwrap_or_default(),
                )
            };
            names.try_get_with(ip, name).await
        });
        let answer = tokio::time::timeout(PATIENCE, lookup).await;
        answer.ok().and_then(Result::ok).and_then(Result::ok).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;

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

    #[tokio::test]
    async fn a_name_server_that_takes_a_moment_is_waited_for() {
        let names = HostNames::default();
        let (release, gate) = mpsc::channel::<()>();
        let ask = move |_| {
            gate.recv().ok();
            Some("late.example".to_owned())
        };
        let lookup = tokio::spawn({
            let names = names.clone();
            async move { names.lookup_with("192.0.2.1".parse().unwrap(), ask).await }
        });
        // Longer than a request used to wait.
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(release);
        assert_eq!(lookup.await.unwrap(), "late.example");
    }

    #[tokio::test]
    async fn slow_name_servers_do_not_take_all_threads() {
        let names = HostNames::default();
        let (started, mut starting) = tokio::sync::mpsc::unbounded_channel();
        let address = |i: usize| IpAddr::from([198, 51, (i / 256) as u8, (i % 256) as u8]);
        let (mut releases, mut slow) = (Vec::new(), Vec::new());
        for i in 0..MOST_LOOKUPS {
            let (release, gate) = mpsc::channel::<()>();
            let (names, started) = (names.clone(), started.clone());
            let ask = move |_| {
                started.send(()).unwrap();
                gate.recv().ok();
                Some("slow.example".to_owned())
            };
            releases.push(release);
            slow.push(tokio::spawn(async move { names.lookup_with(address(i), ask).await }));
        }
        for _ in 0..MOST_LOOKUPS {
            starting.recv().await.unwrap();
        }
        let asked = Arc::new(AtomicU32::new(0));
        let quick = |asked: Arc<AtomicU32>| {
            move |_| {
                asked.fetch_add(1, Ordering::SeqCst);
                Some("quick.example".to_owned())
            }
        };
        let other = address(MOST_LOOKUPS);
        assert_eq!(names.lookup_with(other, quick(asked.clone())).await, "");
        assert_eq!(asked.load(Ordering::SeqCst), 0, "not asked at all");

        drop(releases);
        for lookup in slow {
            assert_eq!(lookup.await.unwrap(), "slow.example");
        }
        assert_eq!(names.lookup_with(other, quick(asked.clone())).await, "quick.example");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }
}
