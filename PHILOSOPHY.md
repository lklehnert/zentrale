# Zentrale's Philosophy

A chat is the unit of work. Its agent has its own SSH identity and runs in a short-lived VM. Regular chats keep their workspace between runs. Private chats keep their data in memory for the session.

Keep interfaces small and provider-independent. The harness and tools use the same contract with every provider. Adapters handle the differences. Share behavior and interface components across chats, keep dependencies few, and make failures easy to trace.

Users can steer and stop their agents. Give each agent only the access it needs. Honor the chat's network choice, show what protection was verified, and remove chat data when its lifetime ends.
