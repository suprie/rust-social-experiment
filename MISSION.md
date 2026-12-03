# Mission: Understand the feed design

## Why

Trace how the Rust Social API decides which posts belong in a timeline. Use that understanding to review feed changes and explain the trade-off between computing visibility on read and maintaining deliveries on write.

## Success looks like

- Find where each feed mode selects the posts for a viewer.
- Predict timeline visibility and delivery rows after a publish, follow, unfollow, or deletion.
- Explain how the write mode preserves the same visibility rules when requests overlap.

## Constraints

- Use short exercises grounded in the repository's code and tests.

## Out of scope

- General Rust syntax and benchmark operations for the first lesson.
