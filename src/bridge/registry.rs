//! Where the bridges on this machine announce themselves to the viewer.
//!
//! The viewer hosts `rewire.v3.BridgeRegistryService` on loopback port
//! [`BRIDGE_REGISTRY_PORT`]. A bridge announces its control endpoint there and
//! renews the announcement as a lease, so a viewer started after a bridge
//! hears of it at the next renewal, and a bridge that dies without
//! withdrawing drops out once its lease runs out. Everything the viewer knows
//! of a bridge it learns over gRPC: this, then the bridge's own
//! `BridgeService`.
//!
//! One viewer per machine can host it. A second one cannot bind the port, and
//! says so instead of listing bridges.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rewire_extras::proto::v3::bridge_registry_service_server::{
    BridgeRegistryService, BridgeRegistryServiceServer,
};
use rewire_extras::proto::v3::{
    AnnounceRequest, AnnounceResponse, WithdrawRequest, WithdrawResponse, BRIDGE_REGISTRY_PORT,
};
use tonic::{Request, Response, Status};

/// The longest lease a bridge may ask for, so a bridge with a broken clock
/// cannot pin a row for good.
const MAX_LEASE: Duration = Duration::from_secs(60);

/// One bridge, as it announced itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The name the bridge goes by. Empty only from a bridge that sends none;
    /// [`key`](Self::key) stands in for it.
    pub bridge_id: String,
    /// Where its control service listens, e.g. `http://127.0.0.1:50123`.
    pub endpoint: String,
    /// Its process id.
    pub pid: u32,
}

impl Announcement {
    /// What the viewer keys this bridge by: its name, or its pid when it
    /// announces none.
    #[must_use]
    pub fn key(&self) -> String {
        if self.bridge_id.is_empty() {
            format!("pid-{}", self.pid)
        } else {
            self.bridge_id.clone()
        }
    }
}

impl From<AnnounceRequest> for Announcement {
    fn from(request: AnnounceRequest) -> Self {
        Self {
            bridge_id: request.bridge_id,
            endpoint: request.endpoint,
            pid: request.pid,
        }
    }
}

struct Lease {
    announcement: Announcement,
    expires: Instant,
}

/// The bridges announced and not yet expired, shared between the gRPC
/// service and the UI.
#[derive(Clone)]
pub struct Registry {
    leases: Arc<Mutex<BTreeMap<String, Lease>>>,
    egui: egui::Context,
}

impl Registry {
    /// An empty registry that repaints `egui` when it changes.
    #[must_use]
    pub fn new(egui: egui::Context) -> Self {
        Self {
            leases: Arc::default(),
            egui,
        }
    }

    /// Where the viewer listens for announcements.
    #[must_use]
    pub fn default_listen() -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, BRIDGE_REGISTRY_PORT))
    }

    /// Bind `listen` and serve announcements on `runtime` until the returned
    /// task is aborted. Binds before returning, so a port taken by another
    /// viewer is reported at once.
    ///
    /// # Errors
    ///
    /// When `listen` cannot be bound.
    pub fn serve(
        &self,
        runtime: &tokio::runtime::Handle,
        listen: SocketAddr,
    ) -> std::io::Result<tokio::task::JoinHandle<()>> {
        let listener = std::net::TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let service = BridgeRegistryServiceServer::new(self.clone());
        Ok(runtime.spawn(async move {
            let listener = match tokio::net::TcpListener::from_std(listener) {
                Ok(listener) => listener,
                Err(error) => {
                    re_log::warn!(target: "rerun::bridges", "Bridge registry stopped: {error}");
                    return;
                }
            };
            let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
            if let Err(error) = tonic::transport::Server::builder()
                .add_service(service)
                .serve_with_incoming(incoming)
                .await
            {
                re_log::warn!(target: "rerun::bridges", "Bridge registry stopped: {error}");
            }
        }))
    }

    /// Every bridge with a live lease, sorted by key. Expired leases are
    /// dropped on the way.
    #[must_use]
    pub fn current(&self) -> Vec<Announcement> {
        let now = Instant::now();
        let mut leases = self.leases();
        leases.retain(|_, lease| lease.expires > now);
        leases
            .values()
            .map(|lease| lease.announcement.clone())
            .collect()
    }

    fn announce(&self, request: AnnounceRequest) {
        let lease = Duration::from_millis(u64::from(request.lease_ms)).min(MAX_LEASE);
        let announcement = Announcement::from(request);
        let fresh = {
            let mut leases = self.leases();
            let fresh = leases
                .get(&announcement.key())
                .is_none_or(|known| known.announcement != announcement);
            leases.insert(
                announcement.key(),
                Lease {
                    announcement,
                    expires: Instant::now() + lease,
                },
            );
            fresh
        };
        if fresh {
            self.egui.request_repaint();
        }
        // Wake once the lease could have run out, so a bridge that stops
        // renewing leaves the list without waiting for some other repaint.
        self.egui.request_repaint_after(lease);
    }

    fn withdraw(&self, request: &WithdrawRequest) {
        let removed = {
            let mut leases = self.leases();
            let key = Announcement {
                bridge_id: request.bridge_id.clone(),
                endpoint: String::new(),
                pid: request.pid,
            }
            .key();
            // Only the process that announced it may withdraw it: a bridge
            // restarted under the same name has already replaced the lease.
            let owned = leases
                .get(&key)
                .is_some_and(|lease| lease.announcement.pid == request.pid);
            owned && leases.remove(&key).is_some()
        };
        if removed {
            self.egui.request_repaint();
        }
    }

    fn leases(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Lease>> {
        self.leases.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[tonic::async_trait]
impl BridgeRegistryService for Registry {
    async fn announce(
        &self,
        request: Request<AnnounceRequest>,
    ) -> Result<Response<AnnounceResponse>, Status> {
        Registry::announce(self, request.into_inner());
        Ok(Response::new(AnnounceResponse {}))
    }

    async fn withdraw(
        &self,
        request: Request<WithdrawRequest>,
    ) -> Result<Response<WithdrawResponse>, Status> {
        Registry::withdraw(self, &request.into_inner());
        Ok(Response::new(WithdrawResponse {}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str, pid: u32, lease_ms: u32) -> AnnounceRequest {
        AnnounceRequest {
            bridge_id: name.to_owned(),
            endpoint: format!("http://127.0.0.1:{pid}"),
            pid,
            lease_ms,
        }
    }

    fn withdrawal(name: &str, pid: u32) -> WithdrawRequest {
        WithdrawRequest {
            bridge_id: name.to_owned(),
            pid,
        }
    }

    fn keys(registry: &Registry) -> Vec<String> {
        registry.current().iter().map(Announcement::key).collect()
    }

    #[test]
    fn lists_what_was_announced_by_key() {
        let registry = Registry::new(egui::Context::default());
        registry.announce(request("arm", 2, 6000));
        registry.announce(request("", 7, 6000));
        registry.announce(request("base", 3, 6000));
        assert_eq!(keys(&registry), ["arm", "base", "pid-7"]);
    }

    #[test]
    fn a_lease_runs_out_and_a_renewal_keeps_it() {
        let registry = Registry::new(egui::Context::default());
        registry.announce(request("arm", 2, 0));
        assert!(registry.current().is_empty(), "a spent lease is gone");
        registry.announce(request("arm", 2, 6000));
        assert_eq!(keys(&registry), ["arm"]);
    }

    #[test]
    fn a_restart_under_the_same_name_replaces_the_old_one() {
        let registry = Registry::new(egui::Context::default());
        registry.announce(request("arm", 2, 6000));
        registry.announce(request("arm", 9, 6000));
        let current = registry.current();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].pid, 9);

        registry.withdraw(&withdrawal("arm", 2));
        assert_eq!(
            keys(&registry),
            ["arm"],
            "the old process cannot withdraw it"
        );
        registry.withdraw(&withdrawal("arm", 9));
        assert!(registry.current().is_empty());
    }

    #[test]
    fn a_second_viewer_cannot_take_the_port() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let first = Registry::new(egui::Context::default());
        let task = first
            .serve(runtime.handle(), SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .unwrap();
        // Bind the same port the OS gave the first one.
        let taken = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap();
        let held = std::net::TcpListener::bind(taken).unwrap();
        let second = Registry::new(egui::Context::default());
        assert!(second.serve(runtime.handle(), taken).is_err());
        drop(held);
        task.abort();
    }
}
