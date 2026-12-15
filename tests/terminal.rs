use std::{
    fs::{self, File},
    io::{self, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::{CommandExt, ExitStatusExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

// Serialize PTY allocation and child spawning until both PTY FDs are CLOEXEC.
static PTY_FIXTURE: Mutex<()> = Mutex::new(());

struct Ui(Child);

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn termios(tty: &File) -> libc::termios {
    let mut attrs = MaybeUninit::uninit();
    assert_eq!(
        unsafe { libc::tcgetattr(tty.as_raw_fd(), attrs.as_mut_ptr()) },
        0
    );
    unsafe { attrs.assume_init() }
}

fn wait_for_output(tty: &mut File, expected: &[u8]) -> Vec<u8> {
    let until = Instant::now() + Duration::from_secs(8);
    let mut output = Vec::new();
    while Instant::now() < until {
        let mut poll = libc::pollfd {
            fd: tty.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut poll, 1, 100) };
        if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        assert!(ready >= 0);
        if ready > 0 {
            let mut chunk = [0; 8192];
            let count = tty.read(&mut chunk).unwrap();
            output.extend_from_slice(&chunk[..count]);
            if output.windows(expected.len()).any(|part| part == expected) {
                return output;
            }
        }
    }
    panic!(
        "missing escape sequence {expected:?}; terminal output: {:?}",
        String::from_utf8_lossy(&output)
    );
}

fn ui_command(config: &Path, ignore_hup: bool) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ansible-tui"));
    command
        .args(["--lang", "en", "--config"])
        .arg(config)
        .arg("ui")
        .env_remove("TMUX")
        .env("TERM", "xterm-256color");
    // The abort test must not leave a core file.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::setrlimit(libc::RLIMIT_CORE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            if ignore_hup
                && (libc::setsid() == -1
                    || libc::signal(libc::SIGHUP, libc::SIG_IGN) == libc::SIG_ERR)
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
}

fn wait_for_exit(ui: &mut Ui) -> ExitStatus {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(status) = ui.0.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < until, "UI failed to exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn pty() -> (File, File) {
    let (mut master, mut slave) = (-1, -1);
    let mut size = libc::winsize {
        ws_row: 24,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                // Darwin takes a mutable pointer; Linux takes a const pointer.
                std::ptr::addr_of_mut!(size),
            )
        },
        0
    );
    let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    (master, slave)
}

fn config(dir: &Path) -> std::path::PathBuf {
    let project = dir.join("project");
    fs::create_dir(&project).unwrap();
    let state = dir.join("state");
    let config = dir.join("config.json");
    fs::write(
        &config,
        serde_json::to_vec(&serde_json::json!({
            "project": project,
            "state": state,
            "tmux_socket": state.join("tmux.sock"),
            "tmux_enabled": false
        }))
        .unwrap(),
    )
    .unwrap();
    config
}

#[test]
fn terminal_is_restored_on_quit_signals_and_abort() {
    let _fixture = PTY_FIXTURE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    for signal in [
        0,
        libc::SIGINT,
        libc::SIGHUP,
        libc::SIGTERM,
        libc::SIGQUIT,
        libc::SIGABRT,
        libc::SIGKILL,
    ] {
        let (mut master, slave) = pty();
        let original = termios(&slave);
        let mut child = Ui(ui_command(&config, false)
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave.try_clone().unwrap()))
            .spawn()
            .unwrap());
        wait_for_output(&mut master, b"\x1b[?1049h");
        assert_eq!(termios(&slave).c_lflag & (libc::ICANON | libc::ECHO), 0);

        if signal == 0 {
            master.write_all(b"\x11").unwrap(); // Ctrl+Q
        } else {
            assert_eq!(
                unsafe { libc::kill(child.0.id() as libc::pid_t, signal) },
                0
            );
        }
        let output = wait_for_output(&mut master, b"\x1b[?1049l\x1b[?25h");
        let mouse_disabled = b"\x1b[?1000l";
        assert!(output
            .windows(mouse_disabled.len())
            .any(|part| part == mouse_disabled));
        let status = wait_for_exit(&mut child);
        let restored = termios(&slave);
        // Darwin can mark pending input during the transition back to ICANON.
        assert_eq!(
            restored.c_lflag & !libc::PENDIN,
            original.c_lflag & !libc::PENDIN,
            "signal {signal}"
        );
        assert_eq!(restored.c_iflag, original.c_iflag);
        assert_eq!(restored.c_oflag, original.c_oflag);
        assert_eq!(restored.c_cflag, original.c_cflag);
        assert_eq!(restored.c_cc, original.c_cc);
        match signal {
            0 => assert!(status.success()),
            libc::SIGABRT | libc::SIGKILL => assert_eq!(status.signal(), Some(signal)),
            _ => assert_eq!(status.code(), Some(128 + signal)),
        }
    }
}

#[test]
fn closing_pty_master_exits_even_without_a_hangup_signal() {
    let _fixture = PTY_FIXTURE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let (input_master, input_slave) = pty();
    let (mut output_master, output_slave) = pty();
    // Keep display writes working so an output EIO cannot hide an input read spin.
    let mut child = Ui(ui_command(&config, true)
        .stdin(Stdio::from(input_slave))
        .stdout(Stdio::from(output_slave.try_clone().unwrap()))
        .stderr(Stdio::from(output_slave))
        .spawn()
        .unwrap());
    wait_for_output(&mut output_master, b"\x1b[?1049h");
    drop(input_master);
    wait_for_output(&mut output_master, b"\x1b[?1049l\x1b[?25h");
    assert_eq!(wait_for_exit(&mut child).code(), Some(128 + libc::SIGHUP));
}
