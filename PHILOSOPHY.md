# Zentrale's Philosophy

A chat is the unit of work. Its agent has its own SSH identity and starts a short-lived VM when work needs one. Regular chats keep their workspace between runs. Private chats keep their data in memory for the session.

Keep interfaces small and provider-independent. The harness and tools use the same contract with every provider. Adapters handle the differences. Share behavior and interface components across chats, keep dependencies few, and make failures easy to trace.

Users can steer and stop their agents. Give each agent only the tools and access it needs. Enforce the chat's network choice, prefer post-quantum protection, show what was verified, and remove chat data when its lifetime ends.
