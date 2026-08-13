#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use manifoldd::registry::{teardown, Registry, Session};
use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
use manifoldd::spawn::SpawnSpec;
use protocol::daemon_msg::TermSize;

struct Fixture {
    session: Arc<Session>,
}

impl Fixture {
    fn zsh() -> Self {
        let (spawner, _) = PtySpawner::new(ConPtyHost::System).expect("macOS kernel PTY");
        let registry = Registry::new();
        let info = registry
            .create(
                &spawner,
                &SpawnSpec {
                    program: "/bin/zsh".into(),
                    args: vec!["-f".into(), "-i".into()],
                    cwd: Some(std::env::temp_dir()),
                    size: TermSize::new(24, 80),
                },
            )
            .expect("spawning real zsh");
        Self {
            session: registry.get(info.id).expect("registered session"),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = teardown(&self.session, None);
    }
}

#[test]
fn real_zsh_has_three_tty_streams_and_accepts_computed_output() {
    let fixture = Fixture::zsh();
    let terminal = fixture.session.terminal().expect("terminal");
    assert_eq!(terminal.info().size, TermSize::new(24, 80));
    fixture
        .session
        .write_input(b"test -t 0 && test -t 1 && test -t 2 && printf 'TTY_%s\\n' 'PASS'\n")
        .unwrap();
    assert!(
        terminal
            .output()
            .wait_for(b"TTY_PASS", Duration::from_secs(3)),
        "zsh did not execute the tty probe"
    );
}
