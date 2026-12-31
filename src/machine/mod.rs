//! Runs steps. All memory is one array of bytes, so nothing here can reach outside of it, and
//! nothing is given back: the source is right whether or not memory is used again.

pub mod lanes;
mod run;
pub mod step;
mod structure;
pub mod system;

use std::collections::HashMap;

use crate::machine::lanes::Lanes;
use crate::machine::step::{Slot, Step};
use crate::syntax::name::Name;
use crate::syntax::source::{At, place};
use crate::typed::Callee;
use crate::types::Ty;

/// What the library keeps about the running program stands here: std/tasks/blocks.sn.
const HOME: usize = 4096;
pub const BLOCK: usize = 64 * 1024;
const STACK: usize = HOME + BLOCK;
const HEAP: usize = 1 << 30;
/// The last frames may be this large.
const MARGIN: usize = 1 << 24;

pub struct Machine {
    pub memory: Vec<u8>,
    /// The first byte that nobody has.
    end: usize,
    pub steps: Vec<Step>,
    places: Vec<At>,
    pub functions: Vec<Function>,
    /// Where each of them begins, or 0 before its first call.
    starts: Vec<u32>,
    known: HashMap<(usize, Vec<Ty>), u32>,
    /// The functions in the order of their steps, to find the one that runs.
    order: Vec<(u32, u32)>,
    texts: Vec<(usize, usize)>,
    text_ids: HashMap<&'static [u8], u32>,
    tables: Vec<Vec<i32>>,
    lanes: Vec<Lanes>,
    sites: Vec<Site>,
    methods: HashMap<(u32, Ty), u32>,
    equals: HashMap<Ty, Option<u32>>,
    hashes: HashMap<Ty, Option<u32>>,
    /// Who called, with the start of their frames.
    frames: Vec<(u32, usize)>,
    /// The step and the frame of whoever asked for something that can call back.
    now: Option<(usize, usize)>,
    /// Where the program goes on when the child that it is for now has become another program: the
    /// step, the frame, how many calls there were, and the slot for its number.
    parent: Option<(usize, usize, usize, Slot)>,
    system: system::System,
}

pub struct Function {
    pub callee: Option<Callee>,
    /// How far its frame reaches.
    size: u32,
}

/// A call through an `any`: which function, and with what.
pub struct Site {
    pub name: Name,
    pub arguments: Vec<Ty>,
    pub gives: Ty,
}

impl Machine {
    pub fn new(room: usize) -> Machine {
        Machine {
            memory: vec![0; room],
            end: HEAP,
            // The first step is where nobody begins.
            steps: vec![Step::Never],
            places: vec![0],
            functions: Vec::new(),
            starts: Vec::new(),
            known: HashMap::new(),
            order: Vec::new(),
            texts: Vec::new(),
            text_ids: HashMap::new(),
            tables: Vec::new(),
            lanes: Vec::new(),
            sites: Vec::new(),
            methods: HashMap::new(),
            equals: HashMap::new(),
            hashes: HashMap::new(),
            frames: Vec::new(),
            now: None,
            parent: None,
            system: system::System::default(),
        }
    }

    // What lowering puts here.

    pub fn function(&mut self, callee: Callee) -> u32 {
        let params = callee.params.iter().map(|one| one.1).collect();
        let key = (std::ptr::from_ref(callee.function) as usize, params);
        if let Some(&known) = self.known.get(&key) {
            return known;
        }
        let id = self.enter(Some(callee));
        self.known.insert(key, id);
        id
    }

    /// A number for a function value.
    pub fn reserve(&mut self) -> u32 {
        self.enter(None)
    }

    fn enter(&mut self, callee: Option<Callee>) -> u32 {
        self.functions.push(Function { callee, size: 0 });
        self.starts.push(0);
        self.starts.len() as u32 - 1
    }

    pub fn add(&mut self, id: u32, steps: Vec<Step>, places: Vec<At>, size: u32) {
        let start = self.steps.len() as u32;
        self.starts[id as usize] = start;
        self.functions[id as usize].size = size;
        self.order.push((start, id));
        self.steps.extend(steps);
        self.places.extend(places);
    }

    pub fn text(&mut self, text: &'static [u8]) -> u32 {
        if let Some(&known) = self.text_ids.get(text) {
            return known;
        }
        // The library reads up to 8 bytes in front of a string.
        let at = self.allocate(text.len() + 8) + 8;
        self.memory[at..at + text.len()].copy_from_slice(text);
        self.texts.push((at, text.len()));
        self.text_ids.insert(text, self.texts.len() as u32 - 1);
        self.texts.len() as u32 - 1
    }

    pub fn table(&mut self, ways: Vec<i32>) -> u32 {
        self.tables.push(ways);
        self.tables.len() as u32 - 1
    }

    pub fn keep_lanes(&mut self, lanes: Lanes) -> u32 {
        self.lanes.push(lanes);
        self.lanes.len() as u32 - 1
    }

    pub fn site(&mut self, name: Name, arguments: Vec<Ty>, gives: Ty) -> u32 {
        self.sites.push(Site { name, arguments, gives });
        self.sites.len() as u32 - 1
    }

    pub fn block(&self) -> usize {
        HOME
    }

    // Memory.

    /// A text with a 0 behind it, as the system lays them out.
    pub fn lay_text(&mut self, text: &str) -> i64 {
        let at = self.allocate(text.len() + 1);
        self.memory[at..at + text.len()].copy_from_slice(text.as_bytes());
        at as i64
    }

    pub fn lay_words(&mut self, words: &[i64]) -> i64 {
        let at = self.allocate(words.len() * 8);
        for (i, &word) in words.iter().enumerate() {
            self.put(at + i * 8, word);
        }
        at as i64
    }

    pub fn allocate(&mut self, size: usize) -> usize {
        let at = self.end;
        self.end += size.div_ceil(16) * 16;
        if self.end > self.memory.len() {
            self.stop("no memory is left");
        }
        at
    }

    #[inline(always)]
    pub fn word(&self, at: usize) -> i64 {
        i64::from_le_bytes(self.memory[at..at + 8].try_into().expect("8 bytes"))
    }

    #[inline(always)]
    pub fn put(&mut self, at: usize, value: i64) {
        self.memory[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// The lowest `size` bytes of a number.
    pub fn read(&self, at: usize, size: u32) -> i64 {
        match size {
            1 => self.memory[at] as i64,
            2 => u16::from_le_bytes([self.memory[at], self.memory[at + 1]]) as i64,
            4 => {
                let bytes = self.memory[at..at + 4].try_into().expect("4 bytes");
                u32::from_le_bytes(bytes) as i64
            }
            _ => self.word(at),
        }
    }

    pub fn write(&mut self, at: usize, size: u32, value: i64) {
        let size = size as usize;
        self.memory[at..at + size].copy_from_slice(&value.to_le_bytes()[..size]);
    }

    #[inline(always)]
    fn copy(&mut self, from: usize, to: usize, size: usize) {
        self.memory.copy_within(from..from + size, to);
    }

    /// The bytes of the string or list whose words stand at a place.
    pub fn bytes(&self, at: usize, stride: usize) -> &[u8] {
        let (from, count) = (self.word(at) as usize, self.word(at + 8) as usize);
        &self.memory[from..from + count * stride]
    }

    /// Where a frame can begin while somebody else's stands.
    fn top(&self) -> usize {
        let Some((step, frame)) = self.now else { return STACK };
        let here = self.order.partition_point(|&(start, _)| start as usize <= step);
        let (_, id) = self.order[here - 1];
        frame + self.functions[id as usize].size as usize
    }

    /// Ends the run with the place in the source.
    fn stop(&self, why: &str) -> ! {
        eprintln!("bootstrap: {why}");
        self.trace();
        std::process::exit(2)
    }

    fn trace(&self) {
        if let Some((step, _)) = self.now {
            eprintln!("  at {}", place(self.places[step]));
        }
        for &(step, _) in self.frames.iter().rev().take(40) {
            eprintln!("  from {}", place(self.places[(step as usize).saturating_sub(1)]));
        }
    }
}
