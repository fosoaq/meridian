//! The player's waypoints of one world, one file per dimension: `meridian/waypoints/<world>/<dimension>.txt` in the
//! game's folder (`meridian_core::waypoint`). A file is read when its dimension is first asked for and written the
//! tick after a change. A mark that is linked also shows in the other dimension of the overworld and Nether pair,
//! at eight times or an eighth of its coordinates.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use meridian_core::waypoint::{Book, Waypoint, crossing};

use crate::disk::{folder, write_atomically};

/// A waypoint as one dimension shows it.
#[derive(Clone, Debug)]
pub struct Shown {
    /// Its place in this dimension: crossed over for a mark of the other dimension.
    pub mark: Waypoint,
    /// Where it is in the book of the dimension it was made in.
    pub index: usize,
    /// Made in the other dimension and shown here across the portal.
    pub foreign: bool,
}

#[derive(Default)]
pub struct Marks {
    /// Where this world's files are: none when the world has no name to keep them under.
    root: Option<PathBuf>,
    books: HashMap<String, Book>,
    dirty: HashSet<String>,
    /// Counts the changes, so what is derived from the books knows when to be made again.
    pub rev: u64,
}

impl Marks {
    /// The waypoints of the world `world` names (`world_key`).
    pub fn open(world: &str) -> Marks {
        let name = folder(world.replace(':', "_").as_str());
        let root = (!name.is_empty())
            .then(|| std::env::current_dir().ok().map(|d| d.join("meridian").join("waypoints").join(name)))
            .flatten();
        Marks { root, ..Marks::default() }
    }

    fn path(&self, dimension: &str) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join(format!("{}.txt", folder(&dimension.replace(':', "_")))))
    }

    /// The book of `dimension`, read from its file the first time.
    pub fn book(&mut self, dimension: &str) -> &mut Book {
        if !self.books.contains_key(dimension) {
            let book = self.read(dimension);
            self.books.insert(dimension.to_owned(), book);
        }
        self.books.get_mut(dimension).expect("the book was just made")
    }

    fn read(&self, dimension: &str) -> Book {
        let Some(path) = self.path(dimension) else { return Book::default() };
        let Ok(text) = std::fs::read_to_string(&path) else { return Book::default() };
        Book::decode(&text).unwrap_or_else(|| {
            // not a book of this format: keep the file as it is, aside, and start a new one
            let _ = std::fs::rename(&path, path.with_extension("bad"));
            Book::default()
        })
    }

    /// Notes that the book of `dimension` changed: it is written the next time [`Marks::save`] runs.
    pub fn changed(&mut self, dimension: &str) {
        self.dirty.insert(dimension.to_owned());
        self.rev += 1;
    }

    /// Writes the books that changed.
    pub fn save(&mut self) {
        for dimension in std::mem::take(&mut self.dirty) {
            let (Some(path), Some(book)) = (self.path(&dimension), self.books.get(&dimension)) else { continue };
            let _ = write_atomically(&path, book.encode().as_bytes());
        }
    }

    /// What `dimension` shows: its own marks, and the other dimension's linked ones, crossed over.
    /// Marks hidden by themselves or by their group are not in it.
    pub fn shown(&mut self, dimension: &str) -> Vec<Shown> {
        let mut out = Vec::new();
        let own = self.book(dimension);
        for (index, mark) in own.marks().iter().enumerate() {
            if own.shown(index) {
                out.push(Shown { mark: mark.clone(), index, foreign: false });
            }
        }
        // the pair's other dimension: crossing from it into this one is the inverse of crossing out of this one
        if let Some((other, out_factor)) = crossing(dimension) {
            let factor = 1.0 / out_factor;
            let book = self.book(other);
            for (index, mark) in book.marks().iter().enumerate() {
                if mark.linked && book.shown(index) {
                    out.push(Shown { mark: mark.crossed(factor), index, foreign: true });
                }
            }
        }
        out
    }
}
