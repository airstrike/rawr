//! A binary min-heap. It stands for any dependency from crates.io: the
//! program uses it but never edits it, and its field and helpers are
//! private.

/// A binary min-heap over `T`.
pub struct MinHeap<T> {
    data: Vec<T>,
}

impl<T: Ord> Default for MinHeap<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Ord> MinHeap<T> {
    /// An empty heap.
    pub fn new() -> Self {
        MinHeap { data: Vec::new() }
    }

    /// The number of entries.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Whether the heap is empty.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Adds `x`.
    pub fn push(&mut self, x: T) {
        self.data.push(x);
        let last = self.data.len() - 1;
        self.sift_up(last);
    }

    /// Removes and returns the smallest entry.
    pub fn pop(&mut self) -> Option<T> {
        if self.data.is_empty() {
            return None;
        }
        let last = self.data.len() - 1;
        self.data.swap(0, last);
        let min = self.data.pop();
        self.sift_down(0);
        min
    }

    /// Replaces `old` with the smaller `new`, keeping the heap ordered.
    pub fn decrease_key(&mut self, old: &T, new: T) {
        let i = self.position(old);
        self.data[i] = new;
        self.sift_up(i);
    }

    /// Whether `x` is in the heap.
    pub fn contains(&self, x: &T) -> bool {
        self.data.contains(x)
    }

    fn position(&self, x: &T) -> usize {
        self.data
            .iter()
            .position(|y| y == x)
            .expect("decrease_key of an entry the heap doesn't hold")
    }

    fn sift_up(&mut self, mut i: usize) {
        while i > 0 {
            let parent = (i - 1) / 2;
            if self.data[i] >= self.data[parent] {
                break;
            }
            self.data.swap(i, parent);
            i = parent;
        }
    }

    fn sift_down(&mut self, mut i: usize) {
        loop {
            let (left, right) = (2 * i + 1, 2 * i + 2);
            let mut smallest = i;
            if left < self.data.len() && self.data[left] < self.data[smallest] {
                smallest = left;
            }
            if right < self.data.len() && self.data[right] < self.data[smallest] {
                smallest = right;
            }
            if smallest == i {
                break;
            }
            self.data.swap(i, smallest);
            i = smallest;
        }
    }
}
