#[allow(
    clippy::unused_async_trait_impl,
    reason = "the rmcp tool_handler macro generates async fns"
)]
pub mod server;

#[cfg(test)]
mod tests;
