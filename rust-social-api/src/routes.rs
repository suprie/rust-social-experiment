use rust_social_core::Operation;

pub const PREFIX: &str = "/v1";

pub enum Method {
    Get,
    Post,
    Delete,
}

pub struct Route {
    pub method: Method,
    pub path: &'static str,
    pub operation: Operation,
}

const fn route(method: Method, path: &'static str, operation: Operation) -> Route {
    Route {
        method,
        path,
        operation,
    }
}

pub const ROUTES: &[Route] = {
    use Method::*;
    use Operation::*;

    &[
        route(Post, "/auth/login", Login),
        route(Get, "/users/{userId}", GetUser),
        route(Get, "/users/{userId}/posts", ListUserPosts),
        route(Get, "/users/{userId}/followers", ListFollowers),
        route(Get, "/users/{userId}/following", ListFollowing),
        route(Post, "/users/{userId}/follow", FollowUser),
        route(Delete, "/users/{userId}/follow", UnfollowUser),
        route(Get, "/timeline", GetTimeline),
        route(Post, "/posts", CreatePost),
        route(Get, "/posts/{postId}", GetPost),
        route(Delete, "/posts/{postId}", DeletePost),
        route(Post, "/posts/{postId}/like", LikePost),
        route(Delete, "/posts/{postId}/like", UnlikePost),
        route(Get, "/posts/{postId}/comments", ListComments),
        route(Post, "/posts/{postId}/comments", CreateComment),
        route(Delete, "/comments/{commentId}", DeleteComment),
    ]
};
