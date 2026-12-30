//! A graph owns one registry. Expansion can recurse through the interpreter,
//! so borrow the entries only for the duration of a single operation.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

#[derive(Default)]
pub(crate) struct Registry {
    entries: RefCell<HashMap<String, Vec<String>>>,
    queried: Cell<bool>,
    frozen: bool,
}

impl Registry {
    pub fn register(&self, key: &str, expression: String) {
        if !self.frozen {
            self.entries
                .borrow_mut()
                .entry(key.into())
                .or_default()
                .push(expression);
        }
    }

    pub fn list(&self, key: &str) -> String {
        if !self.frozen {
            self.queried.set(true);
            // The discovery pass only needs a syntactically valid expression.
            return "[]".into();
        }
        let entries = self.entries.borrow();
        let items = entries.get(key).map(Vec::as_slice).unwrap_or_default();
        format!("[{}]", items.join(", "))
    }

    pub fn take_query(&self) -> bool {
        self.queried.take()
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
    }
}
