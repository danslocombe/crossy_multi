// Ported from Crunda's core/src/ring_buffer.rs; keep it close so changes port across.

use std::mem::MaybeUninit;

pub struct RingBuffer<T> {
    buffer: Box<[MaybeUninit<T>]>,
    pub current_pos: usize,
    pub push_count: usize,
}

impl<T> Default for RingBuffer<T> {
    fn default() -> Self {
        // Setting a number here doesnt really make sense as we dont know the purpose.
        Self::new(32)
    }
}

impl<T: Clone> RingBuffer<T> {
    pub fn new_with_value(size: usize, value: T) -> Self {
        let mut buffer = Vec::new();
        let mut push_count = 0;
        for _i in 0..size {
            buffer.push(MaybeUninit::new(value.clone()));
            push_count += 1;
        }

        Self {
            buffer: buffer.into_boxed_slice(),
            current_pos: 0,
            push_count,
        }
    }
}

impl<T> RingBuffer<T> {
    pub fn new(size: usize) -> Self {
        let mut buffer = Vec::with_capacity(size);
        for _i in 0..size {
            buffer.push(MaybeUninit::uninit());
        }

        Self {
            buffer: buffer.into_boxed_slice(),
            current_pos: 0,
            push_count: 0,
        }
    }

    pub fn push(&mut self, x: T) {
        self.incr_current_pos();

        let mut maybe_x = MaybeUninit::new(x);
        std::mem::swap(&mut maybe_x, &mut self.buffer[self.current_pos]);

        self.push_count += 1;
        if (self.push_count > self.buffer.len()) {
            // We have wrapped around at least once.
            // There is an object at the slot we are writing to.
            // We should cleanup this old object
            unsafe { maybe_x.assume_init_drop() };
        }
    }

    pub fn incr_current_pos(&mut self) {
        self.current_pos += 1;
        if (self.current_pos == self.buffer.len()) {
            self.current_pos = 0;
        }
    }

    pub fn get(&self, offset: i32) -> &T {
        let pos = self.pos_wrapping(offset);
        unsafe { self.buffer[pos].assume_init_ref() }
    }

    pub fn size(&self) -> usize {
        self.buffer.len()
    }

    pub fn pos_wrapping(&self, offset: i32) -> usize {
        // Assume: offset < buffersize
        let size = self.buffer.len() as i32;

        let mut pos = self.current_pos as i32 + offset;
        if (pos < 0) {
            pos += size;
        } else if (pos >= size) {
            pos -= size;
        }

        pos as usize
    }
}

impl<T> Drop for RingBuffer<T> {
    fn drop(&mut self) {
        // Drop all initialized elements in the buffer
        let valid_count = self.push_count.min(self.buffer.len());
        
        for i in 0..valid_count {
            // Calculate position from oldest to newest
            let offset = i as i32 - valid_count as i32 + 1;
            let pos = self.pos_wrapping(offset);
            unsafe {
                self.buffer[pos].assume_init_drop();
            }
        }
    }
}

impl<'a, T> RingBuffer<T> {
    pub fn iter(&'a self) -> RingBufferIter<'a, T> {
        RingBufferIter {
            read_index: 0,
            inner: self,
        }
    }
}

pub struct RingBufferIter<'a, T> {
    read_index: usize,
    inner: &'a RingBuffer<T>,
}

impl<'a, T> Iterator for RingBufferIter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<Self::Item> {
        // Only iterate over valid entries (entries that have been pushed)
        let valid_count = self.inner.push_count.min(self.inner.buffer.len());

        if self.read_index >= valid_count {
            return None;
        }

        // Calculate the actual buffer position, starting from oldest entry
        let offset = self.read_index as i32 - valid_count as i32 + 1;
        let pos = self.inner.pos_wrapping(offset);

        self.read_index += 1;

        Some(unsafe { self.inner.buffer[pos].assume_init_ref() })
    }
}

#[cfg(test)]
mod tests;
