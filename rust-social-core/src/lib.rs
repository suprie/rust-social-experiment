pub mod diagnostics;
mod operation;
mod page;
pub mod responses;
mod store;
mod user;

pub use operation::Operation;
pub use page::{Page, PageError};
pub use store::{DatabaseError, Result, Store, StoreError};
pub use user::{User, parse_id, timestamp};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Read,
    Write,
}

pub enum TransactionMode {
    ReadOnlySnapshot,
    ReadWrite,
}

impl TransactionMode {
    pub fn setup_statement(self) -> Option<&'static str> {
        match self {
            Self::ReadOnlySnapshot => {
                Some("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            }
            Self::ReadWrite => None,
        }
    }
}

pub enum FollowList {
    Followers,
    Following,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RelationshipChange {
    Add,
    Remove,
}
