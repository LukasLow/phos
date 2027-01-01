mod scheduler;
pub(crate) use scheduler::{map, map_with_limit};

#[cfg(test)]
mod tests;
