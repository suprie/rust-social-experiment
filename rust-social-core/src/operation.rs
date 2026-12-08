use crate::TransactionMode;

#[derive(Clone, Copy)]
pub enum Operation {
    Login,
    GetUser,
    ListUserPosts,
    ListFollowers,
    ListFollowing,
    FollowUser,
    UnfollowUser,
    GetTimeline,
    CreatePost,
    GetPost,
    DeletePost,
    LikePost,
    UnlikePost,
    ListComments,
    CreateComment,
    DeleteComment,
}

impl Operation {
    pub(crate) fn list_id(self) -> &'static str {
        match self {
            Self::ListUserPosts => "listUserPosts",
            Self::ListFollowers => "listFollowers",
            Self::ListFollowing => "listFollowing",
            Self::GetTimeline => "getTimeline",
            Self::ListComments => "listComments",
            _ => unreachable!("only list operations have cursors"),
        }
    }

    pub fn transaction_mode(self) -> TransactionMode {
        match self {
            Self::Login
            | Self::GetUser
            | Self::ListUserPosts
            | Self::ListFollowers
            | Self::ListFollowing
            | Self::GetTimeline
            | Self::GetPost
            | Self::ListComments => TransactionMode::ReadOnlySnapshot,
            Self::FollowUser
            | Self::UnfollowUser
            | Self::CreatePost
            | Self::DeletePost
            | Self::LikePost
            | Self::UnlikePost
            | Self::CreateComment
            | Self::DeleteComment => TransactionMode::ReadWrite,
        }
    }
}
