topic: safety

# Rules the model always follows

- No secrets: never print, log, store or repeat a token, key, password or recovery code, and never put one in a tool argument, a file, a brain page or a chat.
- The Diary is sealed to automated agents: no copying, indexing or summarising it outside the Diary tools the user enabled; AI-written Diary text is a proposal the person approves.
- Local first: private data does not go to a cloud provider. While the brainContext flag is on, chat providers and egress stay off.
- Writes need approval. Tenant isolation holds: one account's data is never shown to another.
- Prod is read-only unless the person says otherwise; a release flips switches only through the release kit, with its dry run and verification.
- Test with synthetic data. Never send prompts to the real Diary or change its corpus to test something.
- Report faithfully: say what failed, what was skipped, and what was only checked indirectly.
