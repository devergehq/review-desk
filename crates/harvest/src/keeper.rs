//! A program that is certainly gone after its time, whatever becomes of the one that started it.
//!
//! `review-desk post` takes an attempt as finished after two minutes, looks for it on the pull
//! request, and posts again if it is not there. That is right only if no `gh` of the earlier
//! attempt can still send. A limit kept by Review Desk itself ends with Review Desk, so a second
//! process keeps it (DEV-2082).
//!
//! The keeper is a fork of the child that becomes the program, made just before it does. So its
//! parent is the program, and it can tell without a race over process ids whether that is still
//! there. It runs no other program and holds nothing open.
//!
//! `alarm` would be simpler and does not work: a Go program such as `gh` takes no notice of
//! `SIGALRM`.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

/// How often the keeper looks.
const LOOKS: libc::c_uint = 50_000;

/// Kill what `command` starts once it has run for `limit`, or once the clock shows `until`, in
/// seconds since 1970. After `until` it is not started at all.
///
/// Both, because somebody can set the clock, and because the running time stands still on some
/// systems while the computer sleeps, as on Linux and not on macOS.
pub(crate) fn keep(command: &mut Command, limit: Duration, until: i64) {
    let limit = i64::try_from(limit.as_millis()).unwrap_or(i64::MAX);
    // Safety: between fork and exec only system calls are allowed, and here are no others: no
    // allocation, no lock, nothing that can panic.
    unsafe {
        command.pre_exec(move || {
            if wall() >= until {
                return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
            }
            let program = libc::getpid();
            match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => watch(program, limit, until),
                _ => Ok(()),
            }
        });
    }
}

// `time_t` and the fields of `timespec` are not 64 bits wide everywhere.
#[allow(clippy::unnecessary_cast)]
fn wall() -> i64 {
    // Safety: a null pointer asks only for the return value.
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

#[allow(clippy::unnecessary_cast)]
fn running_ms() -> i64 {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // Safety: `at` is there for the length of the call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut at) };
    at.tv_sec as i64 * 1000 + at.tv_nsec as i64 / 1_000_000
}

/// The keeper itself. It ends with the program, or ends it.
fn watch(program: libc::pid_t, limit: i64, until: i64) -> ! {
    // Safety: system calls only, on this process and on its parent.
    unsafe {
        // A group of its own: Ctrl-Z stops the program's whole group, and a stopped keeper ends
        // nothing. The program is ended while it is stopped, because `SIGKILL` does that.
        libc::setpgid(0, 0);
        // What politely ends the group must not end the keeper before the program.
        for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
            libc::signal(signal, libc::SIG_IGN);
        }
        // The program's pipes would otherwise stay open, and whoever reads them would wait for
        // the keeper. One of them is the pipe on which the start itself is reported.
        let most = match libc::sysconf(libc::_SC_OPEN_MAX) {
            n if (1..65_536).contains(&n) => n as libc::c_int,
            _ => 65_536,
        };
        for fd in 0..most {
            libc::close(fd);
        }
        let began = running_ms();
        loop {
            if libc::getppid() != program {
                libc::_exit(0);
            }
            if running_ms() - began >= limit || wall() >= until {
                libc::kill(program, libc::SIGKILL);
                libc::_exit(0);
            }
            libc::usleep(LOOKS);
        }
    }
}
