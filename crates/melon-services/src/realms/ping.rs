//! `Ping`: TCP connect times to the AWS regions, for `sendPingResults`.

use super::dto::RegionPingResult;
use miraculix::cast::Cast;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The connect timeout, also what a failed connect counts as.
const TIMEOUT: Duration = Duration::from_millis(700);
/// Connects per measurement.
const ATTEMPTS: u32 = 5;

/// `Ping.Region`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PingRegion {
    /// `US_EAST_1`.
    UsEast1,
    /// `US_WEST_2`.
    UsWest2,
    /// `US_WEST_1`.
    UsWest1,
    /// `EU_WEST_1`.
    EuWest1,
    /// `AP_SOUTHEAST_1`.
    ApSoutheast1,
    /// `AP_SOUTHEAST_2`.
    ApSoutheast2,
    /// `AP_NORTHEAST_1`.
    ApNortheast1,
    /// `SA_EAST_1`.
    SaEast1,
}

impl PingRegion {
    /// `values()`.
    pub const ALL: [Self; 8] = [
        Self::UsEast1,
        Self::UsWest2,
        Self::UsWest1,
        Self::EuWest1,
        Self::ApSoutheast1,
        Self::ApSoutheast2,
        Self::ApNortheast1,
        Self::SaEast1,
    ];

    /// `name`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::UsEast1 => "us-east-1",
            Self::UsWest2 => "us-west-2",
            Self::UsWest1 => "us-west-1",
            Self::EuWest1 => "eu-west-1",
            Self::ApSoutheast1 => "ap-southeast-1",
            Self::ApSoutheast2 => "ap-southeast-2",
            Self::ApNortheast1 => "ap-northeast-1",
            Self::SaEast1 => "sa-east-1",
        }
    }

    /// `endpoint`.
    #[must_use]
    pub fn endpoint(self) -> String {
        format!("ec2.{}.amazonaws.com", self.name())
    }
}

/// `Ping.ping(host)`: the mean of five connects to port 80, a failure counting 700 ms. The
/// address is resolved before the clock starts, as `InetSocketAddress` does.
fn ping_host(host: &str) -> i32 {
    let mut sum = Duration::ZERO;
    for _ in 0..ATTEMPTS {
        let address: Option<SocketAddr> =
            (host, 80).to_socket_addrs().ok().and_then(|mut a| a.next());
        let elapsed = address.and_then(|address| {
            let start = Instant::now();
            TcpStream::connect_timeout(&address, TIMEOUT)
                .ok()
                .map(|_| start.elapsed())
        });
        sum += elapsed.unwrap_or(TIMEOUT);
    }
    (sum.as_millis().saturating_as::<u64>() / u64::from(ATTEMPTS)).saturating_as::<i32>()
}

/// `Ping.ping(regions...)`: one warm-up round, then a measured one, fastest first. Blocks for
/// up to 7 s per region.
#[must_use]
pub fn ping(regions: &[PingRegion]) -> Vec<RegionPingResult> {
    for region in regions {
        ping_host(&region.endpoint());
    }
    let mut results: Vec<RegionPingResult> = regions
        .iter()
        .map(|region| RegionPingResult {
            region_name: region.name().to_owned(),
            ping: ping_host(&region.endpoint()),
        })
        .collect();
    results.sort_by_key(|result| result.ping);
    results
}

/// `Ping.pingAllRegions`.
#[must_use]
pub fn ping_all_regions() -> Vec<RegionPingResult> {
    ping(&PingRegion::ALL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions() {
        assert_eq!(
            PingRegion::EuWest1.endpoint(),
            "ec2.eu-west-1.amazonaws.com"
        );
        assert_eq!(ping(&[]).len(), 0);
    }
}
