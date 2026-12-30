// Included in generated native programs. All names in the program are
// compiler-generated indices. The generated code uses the standard library.
#![forbid(unsafe_code)]
#![allow(dead_code, unused, unreachable_code, unconditional_recursion)]
#![recursion_limit = "512"]

use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
enum Text {
    Literal(&'static str),
    Owned(Rc<String>),
}

impl Text {
    fn as_str(&self) -> &str {
        match self {
            Self::Literal(text) => text,
            Self::Owned(text) => text,
        }
    }
}

#[derive(Clone)]
struct Data(Rc<RefCell<Vec<i64>>>);

#[derive(Clone)]
struct Window {
    source: Data,
    offset: usize,
    count: usize,
}

fn print(value: i64) {
    println!("{value}");
}

impl Data {
    fn from(values: Vec<i64>) -> Self {
        Self(Rc::new(RefCell::new(values)))
    }

    fn new(length: i64, initial: i64) -> Self {
        Self::from(vec![initial; length as usize])
    }

    fn unique(mut self) -> Self {
        Rc::make_mut(&mut self.0);
        self
    }

    fn view(&self) -> Window {
        Window {
            source: self.clone(),
            offset: 0,
            count: self.0.borrow().len(),
        }
    }

    fn append(&mut self, value: i64, reserve: i64) {
        if let Some(vec) = Rc::get_mut(&mut self.0) {
            push_row(vec.get_mut(), value, reserve);
        } else {
            let mut next = Vec::with_capacity(reserve as usize);
            next.extend_from_slice(&self.0.borrow());
            next.push(value);
            *self = Self::from(next);
        }
    }

    fn fill(&mut self, value: i64, exclusive: bool) {
        if exclusive || Rc::strong_count(&self.0) == 1 {
            self.0.borrow_mut().fill(value);
        } else {
            let length = self.0.borrow().len();
            *self = Self::from(vec![value; length]);
        }
    }

    fn write(&mut self, index: i64, value: i64, exclusive: bool) -> Result<(), i32> {
        let index = usize::try_from(index).map_err(|_| BOUNDS)?;
        if index >= self.0.borrow().len() {
            return Err(BOUNDS);
        }
        if !exclusive {
            Rc::make_mut(&mut self.0);
        }
        self.0.borrow_mut()[index] = value;
        Ok(())
    }
}

impl Window {
    fn view(&self) -> Self {
        self.clone()
    }

    fn slice(&self, start: i64, end: i64) -> Result<Self, i32> {
        let start = usize::try_from(start).map_err(|_| BOUNDS)?;
        let end = usize::try_from(end).map_err(|_| BOUNDS)?;
        if start > end || end > self.count {
            return Err(BOUNDS);
        }
        Ok(Self {
            source: self.source.clone(),
            offset: self.offset + start,
            count: end - start,
        })
    }

    fn read(&self, index: i64) -> Option<i64> {
        let i = usize::try_from(index).ok()?;
        (i < self.count).then(|| self.source.0.borrow()[self.offset + i])
    }
}

fn push_row<T>(values: &mut Vec<T>, value: T, reserve: i64) {
    if values.len() == values.capacity() {
        values.reserve_exact((reserve as usize).saturating_sub(values.len()));
    }
    values.push(value);
}

fn append_row<T: Clone>(data: &mut Rc<Vec<T>>, value: T, reserve: i64) {
    if let Some(vec) = Rc::get_mut(data) {
        push_row(vec, value, reserve);
    } else {
        let mut next = Vec::with_capacity(reserve as usize);
        next.extend_from_slice(data);
        next.push(value);
        *data = Rc::new(next);
    }
}

fn set_item<T: Clone>(data: &mut Rc<Vec<T>>, index: i64, value: T) -> Result<(), i32> {
    let i = usize::try_from(index).map_err(|_| BOUNDS)?;
    if i >= data.len() {
        return Err(BOUNDS);
    }
    Rc::make_mut(data)[i] = value;
    Ok(())
}

#[derive(Clone, Default)]
struct Table {
    keys: Vec<Text>,
    slots: std::collections::HashMap<String, Option<i64>>,
}
impl Table {
    fn set(table: &mut Rc<Table>, key: Text, value: Option<i64>) {
        let data = Rc::make_mut(table);
        if data.slots.insert(key.as_str().to_owned(), value).is_none() {
            data.keys.push(key);
        }
    }

    fn get(&self, key: Text) -> Option<Option<i64>> {
        self.slots.get(key.as_str()).copied()
    }
}

#[derive(Clone)]
struct Bytes(Rc<RefCell<Vec<u8>>>);

#[derive(Clone)]
enum ByteSource {
    Buffer(Bytes),
    String(Text),
}

#[derive(Clone)]
struct ByteWindow {
    source: ByteSource,
    offset: usize,
    count: usize,
}

impl Bytes {
    fn new(length: i64, initial: i64) -> Self {
        Self(Rc::new(RefCell::new(vec![initial as u8; length as usize])))
    }

    fn view(&self) -> ByteWindow {
        ByteWindow {
            source: ByteSource::Buffer(self.clone()),
            offset: 0,
            count: self.0.borrow().len(),
        }
    }

    fn write(&mut self, index: i64, value: i64, _exclusive: bool) -> Result<(), i32> {
        let i = usize::try_from(index).map_err(|_| BOUNDS)?;
        let byte = u8::try_from(value).map_err(|_| BOUNDS)?;
        *self.0.borrow_mut().get_mut(i).ok_or(BOUNDS)? = byte;
        Ok(())
    }
}

impl Text {
    fn view(&self) -> ByteWindow {
        ByteWindow {
            source: ByteSource::String(self.clone()),
            offset: 0,
            count: self.as_str().len(),
        }
    }
}

impl ByteWindow {
    fn view(&self) -> Self {
        self.clone()
    }
    fn slice(&self, lo: i64, hi: i64) -> Result<Self, i32> {
        let start = usize::try_from(lo).map_err(|_| BOUNDS)?;
        let end = usize::try_from(hi).map_err(|_| BOUNDS)?;
        if start > end || end > self.count {
            return Err(BOUNDS);
        }
        Ok(Self {
            source: self.source.clone(),
            offset: self.offset + start,
            count: end - start,
        })
    }
    fn with_bytes<T>(&self, f: impl FnOnce(&[u8]) -> T) -> T {
        let range = self.offset..self.offset + self.count;
        match &self.source {
            ByteSource::Buffer(data) => f(&data.0.borrow()[range]),
            ByteSource::String(text) => f(&text.as_str().as_bytes()[range]),
        }
    }
    fn read(&self, index: i64) -> Option<i64> {
        let i = usize::try_from(index).ok()?;
        self.with_bytes(|bytes| bytes.get(i).map(|b| i64::from(*b)))
    }
}

fn float_to_int(value: f64, round: bool) -> Result<i64, i32> {
    use numbers::{NONFINITE, OVERFLOW, PRECISION_LOSS};
    if !value.is_finite() {
        return Err(NONFINITE);
    }
    let n = if round {
        value.round_ties_even()
    } else {
        value
    };
    if !(-9223372036854775808.0..9223372036854775808.0).contains(&n) {
        return Err(OVERFLOW);
    }
    if n.fract() != 0.0 {
        return Err(PRECISION_LOSS);
    }
    Ok(n as i64)
}
