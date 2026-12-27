//! Who connects to which server, and how the connection is protected.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio_rustls::rustls::client::ClientConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::CertificateDer;
use tokio_rustls::rustls::RootCertStore;

use super::model::{is_private_ip, DatabaseEngine};
use super::problem::{of_connection, whole_text, Problem, ProblemKind};

/// Everything needed to connect. Has no `Debug`, so that the password cannot
/// end up in a log.
#[derive(Clone, PartialEq)]
pub struct Access {
    pub engine: DatabaseEngine,
    pub host: String,
    pub port: u16,
    /// Empty to look which databases there are.
    pub database: String,
    pub user: String,
    pub password: String,
    pub trust: Trust,
}

/// Which certificate of the server is accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// One the computer trusts.
    System,
    /// One signed by this authority, as a PEM file.
    Certificate(Vec<u8>),
    /// No encryption. Refused for a server that is not in a private network.
    Unprotected,
}

impl Access {
    /// Whether everything is there and the certificate can be read.
    pub fn check(&self) -> Result<(), Problem> {
        for (what, message) in [
            (&self.host, "Enter the name of the database server."),
            (&self.user, "Enter the user of the database."),
        ] {
            if what.trim().is_empty() {
                return Err(Problem::new(ProblemKind::Settings, message));
            }
        }
        self.certificates().map(drop)
    }

    /// The certificates of the file; empty when the computer decides.
    fn certificates(&self) -> Result<Vec<CertificateDer<'static>>, Problem> {
        let Trust::Certificate(pem) = &self.trust else {
            return Ok(Vec::new());
        };
        let found: Result<Vec<_>, _> = CertificateDer::pem_slice_iter(pem).collect();
        match found {
            Ok(found) if !found.is_empty() => Ok(found),
            _ => Err(Problem::new(
                ProblemKind::Settings,
                "The certificate file cannot be read. It has to be a PEM file, which starts with \
                 “-----BEGIN CERTIFICATE-----”.",
            )),
        }
    }

    /// The certificates the computer trusts, for a library that wants a list.
    pub(super) fn trusted(&self) -> Result<Vec<Vec<u8>>, Problem> {
        let own = self.certificates()?;
        if !own.is_empty() {
            return Ok(own.iter().map(|one| one.to_vec()).collect());
        }
        let found = rustls_native_certs::load_native_certs();
        if found.certs.is_empty() {
            return Err(Problem::new(
                ProblemKind::NotTrusted,
                "This computer has no list of trusted certificates.",
            ));
        }
        Ok(found.certs.iter().map(|one| one.to_vec()).collect())
    }

    pub(super) fn tls(&self) -> Result<ClientConfig, Problem> {
        let failed = |error: &(dyn std::error::Error + 'static)| of_connection(whole_text(error));
        let provider = Arc::new(aws_lc_rs::default_provider());
        let start = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|error| failed(&error))?;
        let own = self.certificates()?;
        if own.is_empty() {
            let verifier = rustls_platform_verifier::Verifier::new(provider)
                .map_err(|error| failed(&error))?;
            // Not less checked than usual: this is the check of the system.
            return Ok(start
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth());
        }
        let mut roots = RootCertStore::empty();
        for one in own {
            roots.add(one).map_err(|error| failed(&error))?;
        }
        Ok(start.with_root_certificates(roots).with_no_client_auth())
    }

    /// The addresses behind the name. Without encryption only those that
    /// cannot be reached from the internet.
    pub(super) async fn addresses(&self) -> Result<Vec<SocketAddr>, Problem> {
        let found = tokio::net::lookup_host((self.host.as_str(), self.port))
            .await
            .map_err(|error| Problem::of(ProblemKind::UnknownServer).details(error.to_string()))?;
        let found: Vec<SocketAddr> = found.collect();
        if found.is_empty() {
            return Err(Problem::of(ProblemKind::UnknownServer));
        }
        let open = found.iter().any(|address| !is_private_ip(address.ip()));
        if self.trust == Trust::Unprotected && open {
            return Err(Problem::new(
                ProblemKind::Settings,
                "This server is reached over the internet, so its password and data would be \
                 readable on the way. Turn on encryption in the settings.",
            ));
        }
        Ok(found)
    }

    pub(super) async fn tcp(&self, wait: Duration) -> Result<TcpStream, Problem> {
        let mut last = Problem::of(ProblemKind::NotReachable);
        for address in self.addresses().await? {
            match tokio::time::timeout(wait, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Ok(Err(error)) => {
                    let details = error.to_string();
                    let kind = match error.kind() {
                        io::ErrorKind::PermissionDenied => ProblemKind::NotAllowed,
                        _ => ProblemKind::NotReachable,
                    };
                    last = Problem::of(kind).details(details);
                }
                Err(_) => last = Problem::of(ProblemKind::NotReachable),
            }
        }
        Err(last)
    }
}
