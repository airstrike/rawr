//! The physical bounds of one child process's output streams, which the
//! host refuses past. A runner on wasm starts no process and reads none.

/// Physical child stdout capture bound. `read_bounded` retains at most
/// this many bytes of one child's stdout and refuses a longer stream as
/// truncated. It is the 256 MiB envelope held as a safety number: it is
/// never configurable.
pub const CAPTURE_BYTES: usize = 256 * 1024 * 1024;
/// Physical child stderr tail (1 MiB stream tails).
pub const TAIL_BYTES: usize = 1024 * 1024;

/// Per-stream allocation limits for one child invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    stdout: usize,
    stderr: usize,
}

impl Limits {
    /// The stdout bytes a child may write.
    #[must_use]
    pub const fn stdout(self) -> usize {
        self.stdout
    }

    /// The stderr bytes kept of a child's tail.
    #[must_use]
    pub const fn stderr(self) -> usize {
        self.stderr
    }

    /// The physical capture bounds for a Cargo child: `CAPTURE_BYTES` of
    /// stdout and a `TAIL_BYTES` stderr tail.
    #[must_use]
    pub const fn capture() -> Self {
        Self {
            stdout: CAPTURE_BYTES,
            stderr: TAIL_BYTES,
        }
    }

    /// The physical bounds for a toolchain-discovery child (`rustup which`),
    /// whose whole output is a short path: one stream tail on each side.
    #[must_use]
    pub const fn discovery() -> Self {
        Self {
            stdout: TAIL_BYTES,
            stderr: TAIL_BYTES,
        }
    }

    /// Arbitrary stream bounds for fixtures only. Production physical slots are
    /// filled by `capture()` and `discovery()`, never by an accounting number.
    #[must_use]
    pub const fn fixed(stdout: usize, stderr: usize) -> Self {
        Self { stdout, stderr }
    }
}
