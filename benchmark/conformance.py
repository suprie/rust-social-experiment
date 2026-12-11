#!/usr/bin/env python3
"""Run against a disposable restored fixture and its matching pre-issued tokens."""

import base64
import concurrent.futures
import hashlib
import hmac
import json
import os
from pathlib import Path
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request

BASE = os.environ.get("BASE_URL", "http://127.0.0.1:8000").rstrip("/") + "/v1"
FIXTURE = Path(os.environ.get("FIXTURE_DIR", "benchmark/output/fixture"))
TOKENS = (FIXTURE / "tokens.txt").read_text().splitlines()
MANIFEST = json.loads((FIXTURE / "manifest.json").read_text())
TOKEN_LIFETIME = 24 * 60 * 60


def request(method, path, status=200, *, user=1, body=None, content_type="application/json",
            code=None, token=None):
    headers = {}
    if token or user is not None:
        headers["Authorization"] = "Bearer " + (token or TOKENS[user - 1])
    if body is not None and content_type is not None:
        headers["Content-Type"] = content_type
    data = json.dumps(body).encode() if isinstance(body, dict) else body
    if content_type is None and data is not None:
        # urllib supplies a default form media type when a body has no header.
        headers["Content-Type"] = ""
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    try:
        response = urllib.request.urlopen(req, timeout=45)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        payload = response.read()
        expected = status if isinstance(status, tuple) else (status,)
        assert response.status in expected, (method, path, status, response.status, payload[:500])
        if response.status == 204:
            assert payload == b"", (method, path, payload)
            return None, response.headers
        assert response.headers.get_content_type() == "application/json"
        value = json.loads(payload)
        if code:
            assert set(value) == {"error"} and set(value["error"]) == {"code", "message"}
            assert value["error"]["code"] == code and value["error"]["message"]
        if response.status == 401:
            assert response.headers["WWW-Authenticate"] == 'Bearer realm="rust-social"'
        return value, response.headers


def sql(statement):
    return subprocess.check_output(
        ["psql", "-X", "-At", "--dbname", os.environ["DATABASE_URL"], "-v", "ON_ERROR_STOP=1", "-c", statement],
        text=True,
    ).strip()


def signed_claims(**overrides):
    def encode(value):
        return base64.urlsafe_b64encode(value).rstrip(b"=")

    now = int(time.time())
    claims = {"iss": "rust-social", "aud": "rust-social-api", "sub": "1", "iat": now, "exp": now + TOKEN_LIFETIME}
    claims.update(overrides)
    message = encode(b'{"alg":"HS256"}') + b"." + encode(json.dumps(claims).encode())
    key = base64.urlsafe_b64decode(os.environ["RUST_SOCIAL_TOKEN_KEY"] + "==")
    return (message + b"." + encode(hmac.digest(key, message, hashlib.sha256))).decode()


def pages(path, tie, user=1, check_scope=None, maximum_pages=None):
    cursor = None
    keys = []
    count = 0
    while True:
        query = {"limit": 2}
        if cursor:
            query["cursor"] = cursor
        value, _ = request("GET", path + "?" + urllib.parse.urlencode(query), user=user)
        assert set(value) == {"items", "next_cursor"} and len(value["items"]) <= 2
        keys.extend(tie(item) for item in value["items"])
        count += 1
        cursor = value["next_cursor"]
        if cursor and count == 1 and check_scope:
            check_scope(cursor)
        assert count < 200, path
        if not cursor or count == maximum_pages:
            break
    assert keys == sorted(set(keys), reverse=True), (path, keys)
    return keys


def post_key(row):
    return row["created_at"], int(row["id"])


def follow_key(row):
    return row["followed_at"], int(row["user"]["id"])


def contains(viewer, post_id):
    timeline, _ = request("GET", "/timeline?limit=100", user=viewer)
    ids = [item["id"] for item in timeline["items"]]
    assert len(ids) == len(set(ids))
    return post_id in ids


def create_post(user, body):
    post, headers = request("POST", "/posts", 201, user=user, body={"body": body})
    assert headers["Location"] == f"/v1/posts/{post['id']}"
    assert post["author"]["id"] == str(user) and post["body"] == body
    assert (post["likes_count"], post["comments_count"], post["viewer_has_liked"]) == (0, 0, False)
    return post["id"]


def auth_and_inputs():
    login, headers = request("POST", "/auth/login", (200, 401), user=None,
                             body={"username": "user_1", "password": "rust-social-fixture-password"})
    if headers.get("WWW-Authenticate"):
        # Snapshots seeded before the project rename have the original password.
        assert login["error"]["code"] == "unauthorized"
        login, headers = request("POST", "/auth/login", user=None,
                                 body={"username": "user_1", "password": "ngecap-fixture-password"})
    assert login["token_type"] == "Bearer" and login["expires_in"] == TOKEN_LIFETIME
    assert login["user"]["id"] == "1" and headers["Cache-Control"] == "no-store"
    profile, _ = request("GET", "/users/1", token=login["access_token"])
    assert set(profile) == {"id", "username", "display_name", "bio", "avatar_url", "created_at"}
    assert profile["created_at"] == "2025-01-01T00:00:00.000000Z"
    now = int(time.time())
    legacy_profile, _ = request("GET", "/users/1", token=signed_claims(iat=now, exp=now + 3600))
    assert legacy_profile == profile
    wrong, _ = request("POST", "/auth/login", 401, user=None, body={"username": "user_1", "password": "wrong"}, code="unauthorized")
    unknown, _ = request("POST", "/auth/login", 401, user=None, body={"username": "nonexistent", "password": "wrong"}, code="unauthorized")
    assert wrong == unknown
    request("GET", "/users/nope", 401, user=None, code="unauthorized")
    invalid_tokens = [
        TOKENS[0][:-2] + ("aa" if TOKENS[0][-2:] != "aa" else "bb"),
        signed_claims(sub="9223372036854775807"),
        signed_claims(iat=now - TOKEN_LIFETIME, exp=now),
        signed_claims(iat=now, exp=now + TOKEN_LIFETIME + 1),
        signed_claims(aud="different"),
        signed_claims(iss="different"),
    ]
    for token in invalid_tokens:
        request("GET", "/timeline", 401, token=token, code="unauthorized")
    large_id = "9007199254740993"
    sql(f"""
        INSERT INTO users (id, username, password_hash, display_name)
        SELECT {large_id}, 'conformance_bigint', password_hash, 'Bigint test' FROM users WHERE id = 1
    """)
    try:
        large, _ = request("GET", f"/users/{large_id}", token=signed_claims(sub=large_id))
        assert large["id"] == large_id
    finally:
        sql(f"DELETE FROM users WHERE id = {large_id}")
    for bad_id in ["0", "01", "-1", "x", "9223372036854775808"]:
        request("GET", f"/users/{bad_id}", 400, code="invalid_request")
    for path in ["/users/999999999", "/posts/999999999", "/posts/999999999/comments"]:
        request("GET", path, 404, code="not_found")
    for query in ["limit=0", "limit=101", "limit=2&limit=2", "cursor=x&cursor=y"]:
        request("GET", "/timeline?" + query, 400, code="invalid_request")
    for cursor in ["bad", "a==", "", "x" * 257]:
        request("GET", "/timeline?cursor=" + cursor, 400, code="invalid_cursor")
    request("POST", "/posts", 415, body={"body": "x"}, content_type=None, code="unsupported_media_type")
    request("POST", "/posts", 415, body=b"{}", content_type="application/json; charset=ascii", code="unsupported_media_type")
    for body in [b"{", {"body": " \r\u000b"}, {"body": "x\0"}, {"body": "😀" * 281},
                 {"body": "ok", "author_id": "2"}, {}]:
        request("POST", "/posts", 400, body=body, code="invalid_request")
    request("POST", "/users/1/follow", 409, code="self_follow")
    request("POST", "/posts/999999999/like", 404, code="not_found")
    request("POST", "/posts/999999999/comments", 400, body={}, code="invalid_request")


def pagination():
    def check_scope(cursor):
        for path, user in [("/users/2/posts", 1), ("/timeline", 1), ("/users/1/posts", 2)]:
            request("GET", path + "?cursor=" + cursor, 400, user=user, code="invalid_cursor")

    posts = pages("/users/1/posts", post_key, check_scope=check_scope)
    per_user = MANIFEST["posts_per_user"]
    assert len(posts) == per_user
    last, _ = request("GET", f"/users/1/posts?limit={per_user}")
    assert len(last["items"]) == per_user and last["next_cursor"] is None
    assert len({time for time, _ in posts}) < len(posts), posts
    followers = pages("/users/1/followers", follow_key, maximum_pages=3)
    assert len(followers) == 6 and len({time for time, _ in followers}) == 1
    assert pages("/users/2/following", follow_key)
    comments = pages("/posts/10/comments", post_key)
    assert len(comments) == MANIFEST["comments_stride"]
    assert len({time for time, _ in comments}) < len(comments), comments
    assert pages("/timeline", post_key, maximum_pages=3)


def writes_and_contention():
    author, viewer = 1, 2
    edge = f"/users/{author}/follow"
    post_id = create_post(author, "  Committed fixture check 😀  ")
    assert contains(author, post_id) and contains(viewer, post_id)
    if os.environ.get("FEED_MODE") == "write":
        assert int(sql(f"SELECT count(*) FROM feed_deliveries WHERE post_id = {post_id}")) == MANIFEST["high_author"]["followers"] + 1
    request("DELETE", f"/posts/{post_id}", 403, user=viewer, code="forbidden")
    comment, _ = request("POST", f"/posts/{post_id}/comments", 201, user=viewer, body={"body": "תגובה"})
    comment_id = comment["id"]
    assert comment["post_id"] == post_id and comment["author"]["id"] == str(viewer)
    request("DELETE", f"/comments/{comment_id}", 403, code="forbidden")

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        list(pool.map(lambda _: request("POST", f"/posts/{post_id}/like", 204, user=viewer), range(16)))
    post, _ = request("GET", f"/posts/{post_id}", user=viewer)
    assert (post["likes_count"], post["comments_count"], post["viewer_has_liked"]) == (1, 1, True)
    post, _ = request("GET", f"/posts/{post_id}")
    assert (post["likes_count"], post["comments_count"], post["viewer_has_liked"]) == (1, 1, False)
    for _ in range(2):
        request("DELETE", f"/posts/{post_id}/like", 204, user=viewer)
        request("DELETE", edge, 204, user=viewer)
    assert not contains(viewer, post_id)
    request("POST", edge, 204, user=viewer)
    stamp = sql(f"SELECT created_at FROM follows WHERE follower_id={viewer} AND followee_id={author}")
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        list(pool.map(lambda _: request("POST", edge, 204, user=viewer), range(16)))
    assert stamp == sql(f"SELECT created_at FROM follows WHERE follower_id={viewer} AND followee_id={author}")
    assert contains(viewer, post_id)
    request("DELETE", f"/comments/{comment_id}", 204, user=viewer)
    request("DELETE", f"/comments/{comment_id}", 404, user=viewer, code="not_found")
    request("POST", f"/posts/{post_id}/comments", 201, user=viewer, body={"body": "Deleted by cascade"})
    request("POST", f"/posts/{post_id}/like", 204, user=viewer)
    request("DELETE", f"/posts/{post_id}", 204)
    request("GET", f"/posts/{post_id}", 404, code="not_found")
    assert not contains(author, post_id) and not contains(viewer, post_id)
    for table, column in [("posts", "id"), ("comments", "post_id"), ("likes", "post_id")]:
        assert sql(f"SELECT count(*) FROM {table} WHERE {column}={post_id}") == "0"

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for method, visible in (("DELETE", False), ("POST", True)) * 3:
            publish = pool.submit(create_post, author, "Post during a concurrent edge update")
            change = pool.submit(request, method, edge, 204, user=viewer)
            overlap_post = publish.result()
            change.result()
            assert contains(author, overlap_post) and contains(viewer, overlap_post) == visible
            delete = pool.submit(request, "DELETE", f"/posts/{overlap_post}", 204)
            redundant = pool.submit(request, method, edge, 204, user=viewer)
            delete.result()
            redundant.result()
            assert not contains(viewer, overlap_post)

    repost_id = create_post(author, "Post during a concurrent edge update")
    assert repost_id != post_id and contains(viewer, repost_id)
    request("DELETE", f"/posts/{repost_id}", 204)


def equivalent_deliveries():
    if os.environ.get("FEED_MODE") == "write":
        check = Path(__file__).with_name("check-feed.sql").read_text()
        assert sql(check) == "t", "Derived delivery rows differ from the source graph"


if __name__ == "__main__":
    for check in (auth_and_inputs, pagination, writes_and_contention, equivalent_deliveries):
        check()
        print(f"PASS {check.__name__}")
