use super::*;

#[test]
fn test_empty_buffer_iterator() {
    let buffer: RingBuffer<i32> = RingBuffer::new(5);
    let items: Vec<&i32> = buffer.iter().collect();
    assert_eq!(items.len(), 0);
}

#[test]
fn test_partially_filled_buffer_iterator() {
    let mut buffer = RingBuffer::new(5);
    buffer.push(1);
    buffer.push(2);
    buffer.push(3);

    let items: Vec<&i32> = buffer.iter().collect();
    assert_eq!(items, vec![&1, &2, &3]);
}

#[test]
fn test_fully_filled_buffer_iterator() {
    let mut buffer = RingBuffer::new(4);
    buffer.push(10);
    buffer.push(20);
    buffer.push(30);
    buffer.push(40);

    let items: Vec<&i32> = buffer.iter().collect();
    assert_eq!(items, vec![&10, &20, &30, &40]);
}

#[test]
fn test_wrapped_buffer_iterator() {
    let mut buffer = RingBuffer::new(3);
    buffer.push(1);
    buffer.push(2);
    buffer.push(3);
    buffer.push(4); // Overwrites 1
    buffer.push(5); // Overwrites 2

    let items: Vec<&i32> = buffer.iter().collect();
    // Should contain oldest to newest: 3, 4, 5
    assert_eq!(items, vec![&3, &4, &5]);
}

#[test]
fn test_heavily_wrapped_buffer_iterator() {
    let mut buffer = RingBuffer::new(3);
    for i in 0..10 {
        buffer.push(i);
    }

    let items: Vec<&i32> = buffer.iter().collect();
    // Should contain the last 3 items: 7, 8, 9
    assert_eq!(items, vec![&7, &8, &9]);
}

#[test]
fn test_iterator_order() {
    let mut buffer = RingBuffer::new(5);
    buffer.push(100);
    buffer.push(200);
    buffer.push(300);
    buffer.push(400);
    buffer.push(500);
    buffer.push(600); // Overwrites 100

    let items: Vec<&i32> = buffer.iter().collect();
    // Should iterate from oldest to newest: 200, 300, 400, 500, 600
    assert_eq!(items, vec![&200, &300, &400, &500, &600]);
}

#[test]
fn test_single_element_buffer() {
    let mut buffer = RingBuffer::new(1);
    buffer.push(42);

    let items: Vec<&i32> = buffer.iter().collect();
    assert_eq!(items, vec![&42]);

    buffer.push(99);
    let items: Vec<&i32> = buffer.iter().collect();
    assert_eq!(items, vec![&99]);
}

// Helper struct to track drop calls
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
struct DropTracker {
    id: i32,
    dropped_ids: Rc<RefCell<Vec<i32>>>,
}

impl DropTracker {
    fn new(id: i32, dropped_ids: Rc<RefCell<Vec<i32>>>) -> Self {
        Self { id, dropped_ids }
    }
}

impl Drop for DropTracker {
    fn drop(&mut self) {
        self.dropped_ids.borrow_mut().push(self.id);
    }
}

#[test]
fn test_drop_not_called_when_buffer_not_full() {
    let dropped_ids = Rc::new(RefCell::new(Vec::new()));
    let mut buffer = RingBuffer::new(5);

    // Push 3 elements - none should be dropped yet
    buffer.push(DropTracker::new(1, dropped_ids.clone()));
    buffer.push(DropTracker::new(2, dropped_ids.clone()));
    buffer.push(DropTracker::new(3, dropped_ids.clone()));

    assert_eq!(*dropped_ids.borrow(), Vec::<i32>::new(), "No elements should be dropped when buffer is not full");
}

#[test]
fn test_drop_called_when_element_pushed_out() {
    let dropped_ids = Rc::new(RefCell::new(Vec::new()));
    let mut buffer = RingBuffer::new(3);

    // Fill the buffer completely
    buffer.push(DropTracker::new(1, dropped_ids.clone()));
    buffer.push(DropTracker::new(2, dropped_ids.clone()));
    buffer.push(DropTracker::new(3, dropped_ids.clone()));

    assert_eq!(*dropped_ids.borrow(), Vec::<i32>::new(), "No drops yet when buffer just filled");

    // Push one more - should drop element 1
    buffer.push(DropTracker::new(4, dropped_ids.clone()));
    assert_eq!(*dropped_ids.borrow(), vec![1], "Element 1 should be dropped");

    // Push another - should drop element 2
    buffer.push(DropTracker::new(5, dropped_ids.clone()));
    assert_eq!(*dropped_ids.borrow(), vec![1, 2], "Elements 1 and 2 should be dropped");
}

#[test]
fn test_drop_called_for_each_wrapped_element() {
    let dropped_ids = Rc::new(RefCell::new(Vec::new()));
    let mut buffer = RingBuffer::new(3);

    // Fill buffer
    buffer.push(DropTracker::new(1, dropped_ids.clone()));
    buffer.push(DropTracker::new(2, dropped_ids.clone()));
    buffer.push(DropTracker::new(3, dropped_ids.clone()));

    // Push multiple more elements
    for i in 4..=10 {
        buffer.push(DropTracker::new(i, dropped_ids.clone()));
    }

    // Elements 1-7 should have been dropped (keeping only 8, 9, 10)
    assert_eq!(*dropped_ids.borrow(), vec![1, 2, 3, 4, 5, 6, 7], "First 7 elements should be dropped in order");
}

#[test]
fn test_drop_called_on_buffer_drop() {
    let dropped_ids = Rc::new(RefCell::new(Vec::new()));
    
    {
        let mut buffer = RingBuffer::new(3);
        buffer.push(DropTracker::new(1, dropped_ids.clone()));
        buffer.push(DropTracker::new(2, dropped_ids.clone()));
        buffer.push(DropTracker::new(3, dropped_ids.clone()));
        
        // No elements dropped yet
        assert_eq!(*dropped_ids.borrow(), Vec::<i32>::new());
    } // buffer goes out of scope here
    
    // All remaining elements should be dropped when buffer is dropped
    let mut dropped = dropped_ids.borrow().clone();
    dropped.sort();
    assert_eq!(dropped, vec![1, 2, 3], "All elements should be dropped when buffer is dropped");
}

#[test]
fn test_drop_single_element_buffer_wraparound() {
    let dropped_ids = Rc::new(RefCell::new(Vec::new()));
    let mut buffer = RingBuffer::new(1);

    buffer.push(DropTracker::new(1, dropped_ids.clone()));
    assert_eq!(*dropped_ids.borrow(), Vec::<i32>::new(), "No drop when filling single-element buffer");

    buffer.push(DropTracker::new(2, dropped_ids.clone()));
    assert_eq!(*dropped_ids.borrow(), vec![1], "Element 1 dropped when replaced");

    buffer.push(DropTracker::new(3, dropped_ids.clone()));
    assert_eq!(*dropped_ids.borrow(), vec![1, 2], "Element 2 dropped when replaced");
}
