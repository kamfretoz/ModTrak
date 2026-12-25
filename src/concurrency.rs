/// Best-effort per-thread scheduling priority hint for Linux.
///
/// On Linux, `setpriority(PRIO_PROCESS, 0, prio)` adjusts the calling thread's
/// nice value (`-20..=19`), whereas on macOS/BSD `PRIO_PROCESS` affects the
/// entire process; hence non-Linux targets are left untouched here.
#[inline]
pub fn set_current_thread_nice(nice: i32) {
    #[cfg(target_os = "linux")]
    {
        let clamped = nice.clamp(-20, 19);
        let _ = rustix::process::setpriority_process(None, clamped);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = nice;
    }
}

/// Cache-line padded wrapper (`64` bytes) to eliminate false sharing across threads.
#[repr(align(64))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CachePadded<T>(pub T);

impl<T> CachePadded<T> {
    #[inline]
    pub const fn new(value: T) -> Self {
        Self(value)
    }
}

impl<T> std::ops::Deref for CachePadded<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> std::ops::DerefMut for CachePadded<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub struct TripleWriter<T: Send>(triple_buffer::Input<T>);

pub struct TripleReader<T: Send>(triple_buffer::Output<T>);

pub fn triple_buffer<T: Clone + Send>(initial: T) -> (TripleWriter<T>, TripleReader<T>) {
    let (input, output) = triple_buffer::triple_buffer(&initial);
    (TripleWriter(input), TripleReader(output))
}

impl<T: Send> TripleWriter<T> {
    #[inline]
    pub fn input_mut(&mut self) -> &mut T {
        self.0.input_buffer_mut()
    }

    #[inline]
    pub fn publish(&mut self) {
        let _ = self.0.publish();
    }
}

impl<T: Send> TripleReader<T> {
    /// Swaps in the newest published slot if available, returning `true` when updated.
    #[inline]
    pub fn refresh(&mut self) -> bool {
        self.0.update()
    }

    #[inline]
    pub fn read(&mut self) -> &T {
        self.0.read()
    }

    #[inline]
    pub fn peek(&self) -> &T {
        self.0.output_buffer()
    }
}
