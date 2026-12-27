//! T026 — a throwaway server for the integration tests.
//!
//! The container is brought up by a test and removed along with it. The live server is
//! **never** used (constitution, the "Way of working" section): the checks here change the
//! server's state, and on the live one that would break somebody's viewing.
//!
//! What the container covers and what it does not is worth understanding, so as not to
//! count a check as fuller than it is:
//!
//! | | container | a real VPS |
//! |---|---|---|
//! | file operations, commands, the catalogue, transfers with breaks | yes | yes |
//! | serving over HTTP, the access log, the quality-limit rules (T149) | yes | yes |
//! | services, the network filter, kernel settings, the certificate | **no** | yes |
//!
//! So Phase 7 is checked against a dedicated test VPS rather than here.

use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// What a port is expected to say for itself.
#[derive(Debug, Clone, Copy)]
enum Speaks {
    /// OpenSSH announces its version as soon as it accepts.
    Ssh,
    /// A web server says nothing until it is asked something.
    Http,
}

impl Speaks {
    /// Whether whatever stands behind this address answers as this protocol.
    fn answer_from(self, address: &std::net::SocketAddr) -> Result<bool, String> {
        use std::io::{Read, Write};

        let mut stream = std::net::TcpStream::connect_timeout(address, Duration::from_millis(500))
            .map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_millis(1500)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_millis(1500)))
            .map_err(|e| e.to_string())?;

        if matches!(self, Self::Http) {
            // HTTP/1.0 on purpose: the answer ends with the connection, so nothing has to
            // be parsed to know it finished.
            stream
                .write_all(b"HEAD / HTTP/1.0\r\n\r\n")
                .map_err(|e| e.to_string())?;
        }

        let mut said = [0u8; 64];
        let heard = stream.read(&mut said).map_err(|e| e.to_string())?;
        let said = String::from_utf8_lossy(&said[..heard]);
        Ok(match self {
            Self::Ssh => said.starts_with("SSH-"),
            // Any status at all: a 404 from the root is still a web server answering, and
            // the question here is whether it is up, not whether it serves this path.
            Self::Http => said.starts_with("HTTP/"),
        })
    }
}

/// The image's name. Built once and reused between test runs.
///
/// The number in the tag is the contents' version: when the Dockerfile changes it MUST be
/// raised, or `ensure_image` reuses the old image and the edit quietly has no effect. The
/// same tag stands in the clean-up step in .github/workflows/build.yml.
///
/// Raised to 3 by T149, when the container gained a web server. Leaving it at 2 would have
/// been the worst of the possible outcomes: continuous integration would have taken the old
/// image out of its cache, and the checks of the viewers would have run against a container
/// that serves nothing — passing or failing for reasons unrelated to the code.
///
/// Raised to 5 by T252a, when the container gained its state file. Without it the server
/// reads as somebody else's under the recognition rule, and every changing operation would
/// be refused on it once the detector exists.
pub const IMAGE: &str = "vrcast-test-sshd:5";

/// The prefix of the networks the fixture creates. The clean-up step in
/// .github/workflows/build.yml looks for leftovers by it.
pub const NETWORK_PREFIX: &str = "vrcast-test-net";

/// The name the container answers to inside its own network. The viewer helpers reach the
/// serving by it, since the address is handed out by Docker and is not known in advance.
pub const SERVER_ALIAS: &str = "vrcast-server";

/// The key's passphrase. Not a secret: the key is made on the spot, lives only on this
/// machine and opens nothing but the throwaway container.
pub const KEY_PASSPHRASE: &str = super::test_key::PASSPHRASE;

/// The password inside the container — for checking the second way in. It is set in the
/// Dockerfile too, and the two must be changed together.
pub const ROOT_PASSWORD: &str = "test-container-password";

fn fixtures_dir() -> std::path::PathBuf {
    super::test_key::fixtures_dir()
}

/// The private key for logging in to the container. Made on the first test run and never
/// committed to the repository — see `tests/support/test_key.rs`.
pub fn key_path() -> std::path::PathBuf {
    super::test_key::key_path()
}

fn docker(args: &[&str]) -> std::io::Result<std::process::Output> {
    Command::new("docker").args(args).output()
}

/// A CI child process's ownership token lets its parent clean up after SIGKILL without
/// touching another test run, an application container, or somebody else's Docker work.
pub fn resource_label() -> String {
    std::env::var("VRCAST_TEST_RESOURCE_LABEL").unwrap_or_else(|_| "vrcast.test-fixture=1".into())
}

/// Whether there is a working Docker.
///
/// Without one the integration tests do not run — but do not pretend to have passed either:
/// a test that is quietly skipped is worse than none, because it creates the appearance of a
/// check.
pub fn docker_available() -> bool {
    matches!(docker(&["info", "--format", "{{.ServerVersion}}"]), Ok(o) if o.status.success())
}

/// Build the image.
///
/// The build runs ALWAYS rather than only when the image is missing. With the contents
/// unchanged Docker takes everything from its cache and fits in a fraction of a second,
/// while a new key or an edit to the Dockerfile is picked up by itself. The earlier
/// approach — "there is an image under that tag, so no build is needed" — would quietly
/// leave an earlier key's public half in the container, and logging in would stop working
/// with no hint as to why.
fn ensure_image() -> Result<(), String> {
    let dir = fixtures_dir().join("docker");
    let out = docker(&[
        "build",
        "-t",
        IMAGE,
        "-f",
        dir.join("Dockerfile").to_string_lossy().as_ref(),
        dir.to_string_lossy().as_ref(),
    ])
    .map_err(|e| format!("could not start the image build: {e}"))?;

    if !out.status.success() {
        return Err(format!(
            "the image would not build:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// A running throwaway server.
///
/// Removed when the value is dropped — including when a test fails: otherwise dangling
/// containers would be left in the system after a failed run.
pub struct TestServer {
    id: String,
    /// The port the way in over SSH is published on.
    pub port: u16,
    /// The port the serving is published on (T149).
    pub http_port: u16,
    /// The container's own network. The viewer helpers are attached to it so that each
    /// arrives from an address of its own — see `integration/viewer.rs`.
    network: String,
    /// Our own container, when these tests are themselves running in one and we attached it
    /// to the network above. Kept so it can be detached again on the way out.
    joined: Option<String>,
}

/// Take a network away, and do not give up at the first refusal.
///
/// **Why this is more than one call.** Docker refuses to remove a network anything is still
/// attached to, and a container run with `--rm` is not detached the instant it is killed:
/// for a second or two it is still there, holding the network. A run on 2026-08-28 left two
/// networks out of some two dozen — the same race, lost twice.
///
/// So: try, and if it will not go, ask who is still holding it and take them off by force.
/// A leaked network is not harmless. The pool of addresses they are handed out from is
/// finite, and once it runs out no container starts at all — with a message that says
/// nothing whatever about this place.
pub fn remove_network(network: &str) {
    let mut refusal = String::new();
    for attempt in 0..25 {
        match docker(&["network", "rm", network]) {
            Ok(o) if o.status.success() => return,
            // **Docker says why it will not, and that used to be thrown away.** "has active
            // endpoints" and "not found" are different faults with different fixes, and
            // without the sentence a leak is a name with no explanation attached to it.
            Ok(o) => refusal = String::from_utf8_lossy(&o.stderr).trim().to_owned(),
            Err(e) => refusal = e.to_string(),
        }
        // The first few refusals are the ordinary race, and waiting is the whole answer.
        // After that something is genuinely holding on, and it is named and removed.
        if attempt == 5 {
            if let Ok(out) = docker(&[
                "network",
                "inspect",
                "-f",
                "{{range .Containers}}{{.Name}} {{end}}",
                network,
            ]) {
                for holder in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                    let _ = docker(&["network", "disconnect", "-f", network, holder]);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    // **Giving up quietly is how a leak becomes a mystery.** Twenty-five attempts is five
    // seconds; when they run out, the network is still there and the run carries on as
    // though it had been removed. The guard at the end of the job then reports a dangling
    // network with nothing to say about which test left it or what was holding it.
    let holders = docker(&[
        "network",
        "inspect",
        "-f",
        "{{range .Containers}}{{.Name}} {{end}}",
        network,
    ])
    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    .unwrap_or_default();
    note_leak(&format!(
        "the network {network} would not go after five seconds. Still attached: {}. \
         Docker refused with: {}",
        if holders.is_empty() {
            "nothing"
        } else {
            holders.as_str()
        },
        if refusal.is_empty() {
            "nothing said"
        } else {
            refusal.as_str()
        },
    ));
}

/// Where a note about a leak is left, so that the job that finds the leak can read it.
///
/// Overridable so that a test of the noting can point it somewhere of its own.
fn leak_log() -> std::path::PathBuf {
    match std::env::var_os("VRCAST_LEAK_LOG") {
        Some(path) => std::path::PathBuf::from(path),
        None => std::env::temp_dir().join("vrcast-leaks.log"),
    }
}

/// Say that something leaked, somewhere it will actually be read.
///
/// **This is the fault the last red build was made of.** The note used to be an `eprintln!`,
/// and cargo keeps a test's output to itself unless the test *fails* — so a note about a
/// leak left by a test that passed went nowhere at all. The build then failed at the guard
/// step with one network name and no explanation, twice, and the explanation had been
/// written both times.
///
/// So it goes to stderr **and** to a file the job reads back beside the list of what leaked.
/// A failure to write is swallowed: a note about a leak must not become a second fault.
pub fn note_leak(what: &str) {
    eprintln!("LEAK: {what}");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(leak_log())
    {
        let _ = writeln!(f, "LEAK: {what}");
    }
}

/// Remove every network these tests make that nothing is attached to any more.
///
/// **For the ones no run will ever claim again.** The names carry the process id that made
/// them — `vrcast-deploy-target-931-1-net` — so a network left by a run that was killed is
/// never met by a later run under its own name, and sits there for good. They are not
/// harmless: the pool of addresses is finite, and when it runs out nothing starts at all,
/// with a message that says nothing about this place.
///
/// A job is killed whenever a push supersedes one still running, which is not rare.
pub fn sweep_abandoned_networks() {
    let out = match docker(&["network", "ls", "--format", "{{.Name}}"]) {
        Ok(out) => out,
        // Being unable to list them is not nothing to report: the sweep then does nothing at
        // all, and every network any run leaks stays for good with no sign of why.
        Err(e) => {
            note_leak(&format!("the networks could not be listed at all: {e}"));
            return;
        }
    };
    for name in String::from_utf8_lossy(&out.stdout).lines() {
        let name = name.trim();
        if !name.starts_with("vrcast-test-net-") && !name.starts_with("vrcast-deploy-target-") {
            continue;
        }
        let attached = docker(&[
            "network",
            "inspect",
            "-f",
            "{{range .Containers}}{{.Name}} {{end}}",
            name,
        ])
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();

        if attached.is_empty() {
            // **The refusal used to be swallowed here too.** `let _ = docker(…)` on an empty
            // network reads as "nothing to do", and it is the one line that had to speak: a
            // build stayed red for four runs with three leaked networks and not a word about
            // any of them, and this is where two of the three would have explained
            // themselves. Docker refuses to remove a network with a stale endpoint while
            // `inspect` shows no containers at all — "empty" and "removable" are not the
            // same thing, and only Docker's own sentence tells them apart.
            match docker(&["network", "rm", name]) {
                Ok(o) if o.status.success() => {}
                Ok(o) => note_leak(&format!(
                    "the network {name} has nothing attached and would still not go. Docker \
                     refused with: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                )),
                Err(e) => note_leak(&format!("the network {name} could not be asked about: {e}")),
            }
            continue;
        }

        // **Attached to something that is no longer there.** This is what kept a build red
        // for three runs on 2026-08-28. The sweep skipped every network that had anything
        // attached, which is right while the thing attached exists — and this one was held
        // by an endpoint whose container had been force-removed long before. Nothing was
        // ever going to release it, no later run met the name again (the name carries the
        // process id that made it), and the guard at the end of every job since reported it
        // as that job's leak, including a job whose tests had not compiled.
        //
        // A container that merely *stopped* is left alone: it may belong to a run standing
        // between two of its own steps. Only one that Docker no longer knows at all counts
        // as gone.
        let holders: Vec<&str> = attached.split_whitespace().collect();
        let all_gone = holders
            .iter()
            // `container inspect` rather than plain `inspect`: the latter answers about
            // images and volumes too, and would call a network held by nothing "still in
            // use" because something else shares the name.
            .all(
                |holder| !matches!(docker(&["container", "inspect", holder]), Ok(o) if o.status.success()),
            );
        if !all_gone {
            // **Silent until now, and that silence cost a day.** Three networks were reported
            // by the guard for four runs while this line quietly skipped them — rightly, as
            // it turns out: the containers holding them were still *running*, left by runs
            // the concurrency group had cancelled. Skipping a live holder is correct;
            // saying nothing about it is not, because the guard next door then reports the
            // network with no hint that a container is the reason.
            note_leak(&format!(
                "the network {name} is held by {} — still there, so it was left alone. If \
                 that container is from a run that was cancelled, it is the leak, and the \
                 network is only what it is holding.",
                holders.join(", ")
            ));
            continue;
        }
        for holder in &holders {
            let _ = docker(&["network", "disconnect", "-f", name, holder]);
        }
        let removed = matches!(docker(&["network", "rm", name]), Ok(o) if o.status.success());
        // Said out loud either way. A sweep that quietly tidies up after a fault nobody was
        // told about is how the fault gets to happen again with nothing to go on.
        note_leak(&format!(
            "the network {name} was held by {} — no such container any more. Forced off and \
             {}",
            holders.join(", "),
            if removed { "removed" } else { "STILL THERE" }
        ));
    }
}

/// The container this test process is running in, when there is one and this daemon knows it.
///
/// **Why it is asked at all.** These tests bring servers up through the machine's Docker
/// daemon and then talk to them. From the machine itself, published ports on `127.0.0.1` are
/// exactly right. From inside another container — which is where continuous integration runs
/// them — that loopback is the container's own, and there is nobody on it: every test failed
/// with `Connection refused` on 2026-08-28.
///
/// Naming the machine instead does not work either. The ports are published to the host's
/// loopback on purpose — a container with a root password on it has no business listening on
/// anything else — and a loopback-bound port is not reachable from another container whatever
/// name is used for the host.
///
/// So neither address is asked for: our container joins the network the server is on, and the
/// server answers to its own name there. Nothing is published, nothing is exposed, and the
/// viewer helpers keep the separate addresses milestone C rests on.
pub fn own_container() -> Option<String> {
    // Both halves are needed. The file says "in a container"; the inspect says "and this
    // daemon is the one that made it" — a container talking to some other daemon over a
    // mounted socket would otherwise try to attach an id that daemon has never heard of.
    if !std::path::Path::new("/.dockerenv").exists() {
        return None;
    }
    let id = std::fs::read_to_string("/etc/hostname")
        .ok()?
        .trim()
        .to_owned();
    if id.is_empty() {
        return None;
    }
    let out = docker(&["inspect", "-f", "{{.Id}}", &id]).ok()?;
    out.status.success().then_some(id)
}

/// Makes the name of a network unique within a run.
///
/// The process's number alone will not do: `cargo test` runs the tests of one binary in one
/// process, and two servers brought up in a row would collide over the name.
static NETWORK_SEQ: AtomicU32 = AtomicU32::new(0);

/// Pick a free loopback port ourselves, then explicitly publish that number in Docker.
/// Docker reallocates an anonymous `-p 127.0.0.1::22` on network reconnection (docker/cli
/// #2909). Keeping the old endpoint in a server profile would then test a server that
/// moved, not one whose network recovered. Hold the reservation until just before start.
pub fn reserve_published_port(
    container_port: u16,
) -> Result<(std::net::TcpListener, String), String> {
    let held = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| format!("could not reserve a loopback port: {e}"))?;
    let port = held.local_addr().map_err(|e| e.to_string())?.port();
    Ok((held, format!("127.0.0.1:{port}:{container_port}")))
}

#[test]
fn a_published_port_is_an_explicit_loopback_reservation() {
    let (held, binding) = reserve_published_port(22).unwrap();
    let address = held.local_addr().unwrap();
    assert_eq!(binding, format!("127.0.0.1:{}:22", address.port()));
    assert_ne!(address.port(), 0);
    assert!(std::net::TcpListener::bind(address).is_err());
    drop(held);
    assert!(std::net::TcpListener::bind(address).is_ok());
}

#[test]
fn a_real_network_cut_restores_the_same_published_endpoints() {
    let server = TestServer::start().expect("the fixture did not start");
    let before = (server.port, server.http_port);
    let cut = docker(&[
        "network",
        "disconnect",
        "-f",
        server.network(),
        server.container_id(),
    ])
    .unwrap();
    assert!(cut.status.success());
    let restored = docker(&[
        "network",
        "connect",
        "--alias",
        SERVER_ALIAS,
        server.network(),
        server.container_id(),
    ])
    .unwrap();
    assert!(restored.status.success());
    if server.joined.is_none() {
        let after = (
            server.discover_port("22/tcp").unwrap(),
            server.discover_port("80/tcp").unwrap(),
        );
        assert_eq!(
            after, before,
            "network recovery moved the server to another endpoint"
        );
    }
    server
        .wait_until_ready()
        .expect("the same endpoints must really answer again");
}

impl TestServer {
    /// Bring the container up and wait until it starts accepting connections.
    pub fn start() -> Result<Self, String> {
        // First of all — an intelligible cause instead of an unhelpful "the container would
        // not come up". Caught on a live run on 2026-08-25: Docker had gone to sleep, and
        // ten tests failed with a message the cause could not be read from.
        if !docker_available() {
            return Err(String::from(
                "Docker is not running. Open Docker Desktop and try again: the integration tests bring up a throwaway server in a container.",
            ));
        }
        super::test_key::ensure()?;
        ensure_image()?;

        // A network of its own, rather than the default one. On the default bridge every
        // request from the host reaches the server from one and the same address — the
        // gateway's — and the whole of milestone C rests on telling one viewer from
        // another. On a network of its own each attached helper gets an address of its own,
        // and the serving sees exactly what it would see from different people.
        let network = format!(
            "{NETWORK_PREFIX}-{}-{}",
            std::process::id(),
            NETWORK_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let label = resource_label();
        let out = docker(&["network", "create", "--label", &label, &network])
            .map_err(|e| format!("could not create the network: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the network would not be created:\n{}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }

        // If we are in a container ourselves, we join this network and reach the server by
        // its name on it. Then nothing needs publishing at all — see `own_container`.
        let joined = own_container();
        if let Some(id) = &joined {
            let out = docker(&["network", "connect", &network, id])
                .map_err(|e| format!("could not join the network: {e}"))?;
            if !out.status.success() {
                let _ = docker(&["network", "rm", &network]);
                return Err(format!(
                    "this container would not join the network:\n{}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
        }

        // The OS picks free ports, but Docker receives explicit bindings so that a real
        // disconnect/reconnect restores exactly the endpoint the application knows.
        let published = if joined.is_none() {
            vec![reserve_published_port(22)?, reserve_published_port(80)?]
        } else {
            Vec::new()
        };
        let (held, bindings): (Vec<_>, Vec<_>) = published.into_iter().unzip();
        let mut args: Vec<&str> = vec![
            "run",
            "-d",
            "--rm",
            "--label",
            &label,
            "--network",
            &network,
            "--network-alias",
            SERVER_ALIAS,
        ];
        for binding in &bindings {
            args.extend_from_slice(&["-p", binding]);
        }
        args.push(IMAGE);
        drop(held);
        let out = docker(&args).map_err(|e| format!("could not start the container: {e}"))?;
        if !out.status.success() {
            // The network is removed here and not left to `Drop`: there is no value to drop
            // yet, and a leftover network would outlive the run.
            if let Some(id) = &joined {
                let _ = docker(&["network", "disconnect", "-f", &network, id]);
            }
            let _ = docker(&["network", "rm", &network]);
            return Err(format!(
                "the container would not start:\n{}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();

        // The value owns the container and the network from this moment: should parsing a
        // port or waiting for readiness fail, both are cleaned up on drop rather than left
        // hanging.
        let mut server = Self {
            id,
            port: 0,
            http_port: 0,
            network,
            joined,
        };
        if server.joined.is_some() {
            // Reached on the network itself: the ports are the container's own, not a pair
            // the machine happened to have free.
            server.port = 22;
            server.http_port = 80;
        } else {
            server.port = server.discover_port("22/tcp")?;
            server.http_port = server.discover_port("80/tcp")?;
        }
        server.wait_until_ready()?;
        Ok(server)
    }

    fn discover_port(&self, spec: &str) -> Result<u16, String> {
        let out = docker(&["port", &self.id, spec])
            .map_err(|e| format!("could not learn the port {spec}: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines()
            .find_map(|l| l.rsplit(':').next())
            .and_then(|p| p.trim().parse::<u16>().ok())
            .ok_or_else(|| {
                format!(
                    "the port {spec} could not be parsed from \"{}\"",
                    text.trim()
                )
            })
    }

    /// Wait until the server starts accepting connections.
    ///
    /// The service does not come up instantly, and connecting right after the container
    /// starts would fail for reasons other than our code. What is waited for is readiness
    /// itself rather than "let us just wait a bit".
    pub(super) fn wait_until_ready(&self) -> Result<(), String> {
        // Both ways in, and both are waited for. Waiting only for the way in over SSH would
        // let a test start while the serving is still coming up, and it would fail once in
        // a while for a reason having nothing to do with it — the worst kind of check,
        // since a flickering one teaches people to run it again until it goes green.
        self.wait_until_answers(self.port, "the way in over SSH", Speaks::Ssh)?;
        self.wait_until_answers(self.http_port, "the serving", Speaks::Http)?;
        Ok(())
    }

    /// Wait until the service **answers**, not until its port accepts.
    ///
    /// **An open port proves nothing** (R-20), and this is where the project learned it a
    /// second time. Docker publishes a port by putting a proxy in front of the container:
    /// the proxy accepts a connection whether or not anything inside is listening yet, and
    /// then resets it. A wait that stopped at "the port accepts" therefore stopped too
    /// early, and the sleep that followed papered over the gap on a fast machine and not on
    /// a loaded one. Continuous integration failed on 2026-08-26 with `Connection reset by
    /// peer` while probing a host key — in a test that had nothing to do with the change it
    /// was run for, which is the worst kind of failure: it teaches people to press the
    /// button again.
    ///
    /// So the proof is the protocol's own first words. OpenSSH says who it is the moment it
    /// accepts; a web server is asked something and has to answer.
    fn wait_until_answers(&self, port: u16, what: &str, speaks: Speaks) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        // Through `host`, not through the loopback written out here. That was the whole of
        // the 2026-08-28 failure: the address handed to the tests had been fixed, and the
        // readiness probe went on knocking at a loopback with nobody behind it.
        let address = std::net::ToSocketAddrs::to_socket_addrs(&(self.host(), port))
            .map_err(|e| {
                format!(
                    "the address {}:{port} could not be resolved: {e}",
                    self.host()
                )
            })?
            .next()
            .ok_or_else(|| format!("the address {}:{port} resolved to nothing", self.host()))?;

        let mut last = String::from("nothing accepted the connection at all");
        while Instant::now() < deadline {
            match speaks.answer_from(&address) {
                Ok(true) => return Ok(()),
                Ok(false) => last = String::from("something answered, but not this protocol"),
                Err(e) => last = e,
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(format!(
            "{what} in the container did not answer within 30 seconds ({last}). \
             The container's log:\n{}",
            self.sshd_log().unwrap_or_default()
        ))
    }

    /// Run a command inside the container, going around our own access layer.
    ///
    /// Needed to set conditions up and to check consequences **independently** of the very
    /// code under test: checking a result with the same means that produced it is not
    /// checking anything.
    pub fn exec_inside(&self, script: &str) -> Result<String, String> {
        let out = docker(&["exec", &self.id, "bash", "-lc", script])
            .map_err(|e| format!("could not run the command in the container: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the command in the container failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Where the server answers **for whoever is asking**.
    ///
    /// From the machine, that is the loopback the ports are published on. From inside another
    /// container it is the server's own name on the network we joined — see `own_container`
    /// for why neither the loopback nor the machine's name will do there.
    pub fn host(&self) -> &'static str {
        if self.joined.is_some() {
            SERVER_ALIAS
        } else {
            "127.0.0.1"
        }
    }

    /// The name of the container's network — the one the viewer helpers are attached to.
    pub fn network(&self) -> &str {
        &self.network
    }

    /// The container's own id, for `docker` commands this module does not already wrap —
    /// fault injection (T570) being the reason one exists: `docker network disconnect`
    /// needs a name or an id, and there is no way to sever a container's networking through
    /// SSH commands run *inside* it (the very last command to run would be the one cutting
    /// its own connection off).
    pub fn container_id(&self) -> &str {
        &self.id
    }

    /// The serving's access log, as the server itself wrote it.
    ///
    /// Half of what is known about a viewer is read out of here (R-02), and the check of
    /// the parsing is written against this shape. Absent means empty rather than an error:
    /// Caddy creates the file on the first request, and "nobody has asked for anything yet"
    /// is a normal state rather than a failure.
    pub fn access_log(&self) -> Result<String, String> {
        self.exec_inside("cat /var/log/caddy/access.log 2>/dev/null || true")
    }

    /// Wait for a line about the given path to appear in the access log.
    ///
    /// The log is written after the answer has gone out, so looking at it straight after a
    /// request is a race. When the time is up the error carries the log itself — so that a
    /// failure shows at once what the server really recorded.
    pub fn wait_in_access_log(&self, needle: &str, limit: Duration) -> Result<String, String> {
        let deadline = Instant::now() + limit;
        loop {
            let log = self.access_log()?;
            if log.contains(needle) {
                return Ok(log);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "\"{needle}\" did not appear in the access log in the time allowed. The log:\n{log}"
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Put a local file into the container, going around our own access layer.
    ///
    /// Needed to set conditions up independently of the code under test: planting a
    /// half-downloaded file by its own means would check that the code agrees with
    /// itself.
    pub fn put_file(&self, local: &std::path::Path, remote: &str) -> Result<(), String> {
        let out = docker(&[
            "cp",
            local.to_string_lossy().as_ref(),
            &format!("{}:{remote}", self.id),
        ])
        .map_err(|e| format!("could not run docker cp: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the file could not be put into the container: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(())
    }

    /// sshd's log — what the service writes to the container's error stream (it is run with
    /// `-e`).
    ///
    /// There is no log file of its own in the container: no system-log daemon is installed
    /// there. The test used to check /var/log/auth.log — the file did not exist, and the
    /// check "no login attempt reached the server" passed whatever the behaviour.
    pub fn sshd_log(&self) -> Result<String, String> {
        let out =
            docker(&["logs", &self.id]).map_err(|e| format!("could not read the log: {e}"))?;
        // stdout and stderr are put together: sshd writes to stderr, but there is no point
        // separating them.
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok(text)
    }

    /// Wait for a line to appear in sshd's log.
    ///
    /// The log is written asynchronously: checking it right after an action is a race. When
    /// the time is up an error comes back holding the log itself — so that a failure shows
    /// at once what the server really recorded.
    pub fn wait_in_sshd_log(&self, needle: &str, limit: Duration) -> Result<String, String> {
        let deadline = Instant::now() + limit;
        loop {
            let log = self.sshd_log()?;
            if log.contains(needle) {
                return Ok(log);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the line \"{needle}\" did not appear in sshd's log in the time allowed. The log:\n{log}"
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        // `kill` only acknowledges exit; asynchronous --rm may still be deleting a large
        // slow-film layer when the test process ends. Own the removal request and wait
        // for it instead of leaving a "removal in progress" object for the CI parent.
        let _ = docker(&["rm", "-f", &self.id]);
        // Ourselves off the network first, or removing it is refused for as long as we hold
        // it: Docker will not remove a network with anything still attached.
        if let Some(id) = &self.joined {
            let _ = docker(&["network", "disconnect", "-f", &self.network, id]);
        }
        remove_network(&self.network);
    }
}

/// Switch the log on if it was asked for through `VRCAST_LOG`.
///
/// Only on request. The log here is not a convenience but the other half of the check
/// against leaking secrets (T064, T128, SC-011): it sets the level to `trace` so that
/// talkative libraries lay out everything they know, and searches that for traces of the
/// key. Switching it on always would bury an ordinary run in output nobody reads — and then
/// nobody would notice anything in it either.
///
/// Calling it again is harmless: the subscriber is set through `try_init`.
pub fn logging_if_requested() {
    if std::env::var_os("VRCAST_LOG").is_some() {
        vrcast_studio_lib::logging::init();
    }
}

/// Deliberately write a secret into the log — to check that it gets cut out.
///
/// Without this the search for leaks proved nothing, and that was found by measuring: with
/// redaction switched off COMPLETELY the run still came out clean. The reason turned out to
/// be harmless — the passphrase simply never gets written anywhere — but a check that is
/// equally silent with the protection working and with it removed checks nothing.
///
/// The line goes through the same writer as the whole application log, so its fate is the
/// answer to "does redaction work in this run".
///
/// Call it ONLY after the secret has been registered: before registration it leaks by
/// rights, and the check fails fairly but beside the point.
pub fn canary(secret: &str) {
    if std::env::var_os("VRCAST_LOG").is_some() {
        tracing::trace!(probe = %secret, "a probe for secret redaction");
    }
}

/// Remove the deployment containers left by runs that were killed rather than finished.
///
/// **The leak itself, found on 2026-08-28.** `DeployTarget::drop` removes its container, and a
/// cancelled job never runs a `Drop`. The workflow cancels the previous run on every push
/// (`cancel-in-progress: true`), so this is not a rare event — three of them were found
/// running, one for four hours. They hold their networks, which is why the network guard kept
/// reporting networks that nothing could remove, and why the containers themselves went
/// unmentioned: the guard for those could not see them (its two filters ANDed).
///
/// **Not our own.** The name carries the process id that made it, so a container from another
/// process is from another run — and with `cancel-in-progress: true` there is never a second
/// live run of this workflow on the same branch to take one from. This deliberately does not
/// try to work out whether that process is still alive: these tests run inside a container of
/// their own, so a process id from a previous run means nothing in this one's numbering, and
/// a liveness check across that boundary would answer confidently and wrongly.
pub fn sweep_abandoned_targets(own_prefix: &str) {
    let Ok(out) = docker(&[
        "ps",
        "-a",
        "--filter",
        "name=vrcast-deploy-target",
        "--format",
        "{{.Names}}",
    ]) else {
        note_leak("the deployment containers could not be listed at all");
        return;
    };
    for name in String::from_utf8_lossy(&out.stdout).lines() {
        let name = name.trim();
        if name.is_empty() || name.starts_with(own_prefix) {
            continue;
        }
        let removed = matches!(docker(&["rm", "-f", name]), Ok(o) if o.status.success());
        note_leak(&format!(
            "the container {name} was left by a run that did not finish. {}",
            if removed {
                "Removed."
            } else {
                "IT WOULD NOT GO."
            }
        ));
    }
}

#[cfg(test)]
mod noting {
    /// **The check for the thing that actually failed.** Not for the leak — for the note
    /// about it. Two red builds reported a network name and nothing else while the
    /// explanation sat in a stream cargo throws away for a test that passed, and a
    /// diagnostic that cannot be read is the same as no diagnostic.
    ///
    /// Needs no Docker: what broke was the writing, not the removing.
    #[test]
    fn a_note_about_a_leak_lands_somewhere_it_can_be_read() {
        let path = std::env::temp_dir().join(format!(
            "vrcast-leak-note-{}.log",
            uuid::Uuid::new_v4().simple()
        ));
        // SAFETY: single-threaded by the harness's own `--test-threads=1`, which these
        // tests require for their containers.
        unsafe { std::env::set_var("VRCAST_LEAK_LOG", &path) };

        super::note_leak("the network vrcast-deploy-target-1-0-net would not go");
        super::note_leak("and a second one, so that one note does not overwrite the other");

        let written = std::fs::read_to_string(&path).expect("nothing was written down at all");
        assert!(
            written.contains("vrcast-deploy-target-1-0-net"),
            "the note went nowhere a later step could read it: {written:?}"
        );
        assert_eq!(
            written.lines().count(),
            2,
            "the second note replaced the first — a run that leaks twice would explain once"
        );

        unsafe { std::env::remove_var("VRCAST_LEAK_LOG") };
        let _ = std::fs::remove_file(&path);
    }
}
