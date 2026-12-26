//! The vector behind `Value::Vec`: persistent, in two forms that no program
//! can tell apart (equality, hash, order and every operation agree).
//!
//! - Up to [`SMALL`] items it is one shared slice (`Rc<Vec>`), copied whole
//!   by a change to a shared one. Most game vectors (positions, velocities,
//!   `[cx cz]` keys) are this small, and imbl would spend a 64-item chunk
//!   (about 4 KB) on each.
//! - Past that it is an imbl vector (a tree of 64-item chunks), where a
//!   change on a shared vector copies O(log n) nodes instead of everything.
//!
//! A vector that grows past [`SMALL`] becomes big. One that is cut down by
//! `subvec`, `empty`, `filter` or the like becomes small again; `pop` leaves
//! the form alone, so a stack pushing and popping around the limit does not
//! convert back and forth.

use crate::value::Value;
use std::rc::Rc;

/// The most items a vector keeps in its small form.
pub const SMALL: usize = 32;

#[derive(Clone)]
pub enum Vector {
    Small(Rc<Vec<Value>>),
    /// Behind an Rc so a `Value` stays 24 bytes (an imbl vector is 56)
    /// and a clone is one count, not a copy of the tree's root.
    Big(Rc<imbl::Vector<Value>>),
}

impl Default for Vector {
    fn default() -> Vector {
        Vector::new()
    }
}

impl Vector {
    /// An empty vector. All empty ones on a thread share one slice, so
    /// making one (or `std::mem::take`, as dropping a value does) does not
    /// allocate.
    pub fn new() -> Vector {
        thread_local! {
            static EMPTY: Rc<Vec<Value>> = Rc::new(Vec::new());
        }
        Vector::Small(
            EMPTY
                .try_with(Rc::clone)
                .unwrap_or_else(|_| Rc::new(Vec::new())),
        )
    }

    /// A vector of `items`, in the form that fits their number.
    pub fn from_vec(mut items: Vec<Value>) -> Vector {
        if items.is_empty() {
            Vector::new()
        } else if items.len() <= SMALL {
            items.shrink_to_fit();
            Vector::Small(Rc::new(items))
        } else {
            Vector::Big(Rc::new(items.into_iter().collect()))
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Vector::Small(v) => v.len(),
            Vector::Big(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, i: usize) -> Option<&Value> {
        match self {
            Vector::Small(v) => v.get(i),
            Vector::Big(v) => v.get(i),
        }
    }

    pub fn front(&self) -> Option<&Value> {
        self.get(0)
    }

    pub fn last(&self) -> Option<&Value> {
        match self {
            Vector::Small(v) => v.last(),
            Vector::Big(v) => v.last(),
        }
    }

    pub fn iter(&self) -> Iter<'_> {
        match self {
            Vector::Small(v) => Iter::Small(v.iter()),
            Vector::Big(v) => Iter::Big(v.iter()),
        }
    }

    /// True when both are the same shared storage (so equal at once).
    pub fn ptr_eq(&self, other: &Vector) -> bool {
        match (self, other) {
            (Vector::Small(a), Vector::Small(b)) => Rc::ptr_eq(a, b),
            (Vector::Big(a), Vector::Big(b)) => a.ptr_eq(b),
            _ => false,
        }
    }

    pub fn push_back(&mut self, x: Value) {
        match self {
            Vector::Small(v) if v.len() < SMALL => Rc::make_mut(v).push(x),
            Vector::Small(v) => {
                let mut big: imbl::Vector<Value> = v.iter().cloned().collect();
                big.push_back(x);
                *self = Vector::Big(Rc::new(big));
            }
            Vector::Big(v) => Rc::make_mut(v).push_back(x),
        }
    }

    pub fn pop_back(&mut self) -> Option<Value> {
        match self {
            Vector::Small(v) => {
                if v.is_empty() {
                    None
                } else {
                    Rc::make_mut(v).pop()
                }
            }
            Vector::Big(v) => Rc::make_mut(v).pop_back(),
        }
    }

    /// Replaces item `i` (which must exist), returning the old one.
    pub fn set(&mut self, i: usize, x: Value) -> Value {
        match self {
            Vector::Small(v) => std::mem::replace(&mut Rc::make_mut(v)[i], x),
            Vector::Big(v) => Rc::make_mut(v).set(i, x),
        }
    }

    /// Item `i`, to change where it is: None when something else holds this
    /// vector too, or it has no such item.
    pub fn own_slot(&mut self, i: usize) -> Option<&mut Value> {
        match self {
            Vector::Small(v) => Rc::get_mut(v)?.get_mut(i),
            Vector::Big(v) => Rc::get_mut(v)?.get_mut(i),
        }
    }

    /// The items from `range`, as a vector of their own.
    pub fn slice(&self, range: std::ops::Range<usize>) -> Vector {
        match self {
            Vector::Small(v) => Vector::Small(Rc::new(v[range].to_vec())),
            Vector::Big(v) => {
                if range.len() <= SMALL {
                    Vector::Small(Rc::new(range.map(|i| v[i].clone()).collect()))
                } else {
                    Vector::Big(Rc::new((**v).clone().slice(range)))
                }
            }
        }
    }

    /// Adds all of `other`'s items at the end.
    pub fn append(&mut self, other: Vector) {
        match (&mut *self, other) {
            (Vector::Big(a), Vector::Big(b)) => {
                Rc::make_mut(a).append(Rc::try_unwrap(b).unwrap_or_else(|b| (*b).clone()))
            }
            (_, other) => self.extend(other),
        }
    }

    /// Mutable access to each item in turn (copies shared storage first).
    pub fn for_each_mut(&mut self, mut f: impl FnMut(&mut Value)) {
        match self {
            Vector::Small(v) => Rc::make_mut(v).iter_mut().for_each(f),
            Vector::Big(v) => Rc::make_mut(v).iter_mut().for_each(&mut f),
        }
    }
}

impl std::ops::Index<usize> for Vector {
    type Output = Value;
    fn index(&self, i: usize) -> &Value {
        self.get(i).expect("vector index out of range")
    }
}

impl PartialEq for Vector {
    fn eq(&self, other: &Vector) -> bool {
        self.ptr_eq(other)
            || (self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b))
    }
}

impl std::fmt::Debug for Vector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl FromIterator<Value> for Vector {
    fn from_iter<I: IntoIterator<Item = Value>>(it: I) -> Vector {
        let mut it = it.into_iter();
        // Collect up to the limit plainly; only a longer one becomes imbl.
        let mut items: Vec<Value> = Vec::with_capacity(it.size_hint().0.min(SMALL + 1));
        for x in it.by_ref() {
            items.push(x);
            if items.len() > SMALL {
                let mut big: imbl::Vector<Value> = items.into_iter().collect();
                big.extend(it);
                return Vector::Big(Rc::new(big));
            }
        }
        Vector::from_vec(items)
    }
}

impl Extend<Value> for Vector {
    fn extend<I: IntoIterator<Item = Value>>(&mut self, it: I) {
        for x in it {
            self.push_back(x)
        }
    }
}

impl From<Vec<Value>> for Vector {
    fn from(v: Vec<Value>) -> Vector {
        Vector::from_vec(v)
    }
}

pub enum Iter<'a> {
    Small(std::slice::Iter<'a, Value>),
    Big(imbl::vector::Iter<'a, Value, imbl::shared_ptr::DefaultSharedPtr>),
}

impl<'a> Iterator for Iter<'a> {
    type Item = &'a Value;
    fn next(&mut self) -> Option<&'a Value> {
        match self {
            Iter::Small(i) => i.next(),
            Iter::Big(i) => i.next(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Iter::Small(i) => i.size_hint(),
            Iter::Big(i) => i.size_hint(),
        }
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Iter::Small(i) => i.next_back(),
            Iter::Big(i) => i.next_back(),
        }
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl<'a> IntoIterator for &'a Vector {
    type Item = &'a Value;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

pub enum IntoIter {
    Small(std::vec::IntoIter<Value>),
    Big(imbl::vector::ConsumingIter<Value, imbl::shared_ptr::DefaultSharedPtr>),
}

impl Iterator for IntoIter {
    type Item = Value;
    fn next(&mut self) -> Option<Value> {
        match self {
            IntoIter::Small(i) => i.next(),
            IntoIter::Big(i) => i.next(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            IntoIter::Small(i) => i.size_hint(),
            IntoIter::Big(i) => i.size_hint(),
        }
    }
}

impl IntoIterator for Vector {
    type Item = Value;
    type IntoIter = IntoIter;
    fn into_iter(self) -> IntoIter {
        match self {
            Vector::Small(v) => IntoIter::Small(
                Rc::try_unwrap(v)
                    .unwrap_or_else(|v| (*v).clone())
                    .into_iter(),
            ),
            Vector::Big(v) => {
                IntoIter::Big(Rc::try_unwrap(v).unwrap_or_else(|v| (*v).clone()).into_iter())
            }
        }
    }
}
