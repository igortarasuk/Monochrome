Captured with the `age` crate 0.12.1 (x25519 recipient, as Monochrome's vault
wrote `vault.age` before 2026-10-25), by the vault's own `file::write`.
`identity.txt` is a throwaway test identity, not a real key.

- `small.age`: `{"acme-token":"s3cr3t-value-ENG-1","deploy":"päss \"q\" \\ end"}`
- `big.age`: `{"big": <150000 chars a..z repeating>}` (three payload chunks)
- `exact.age`: `{"x": <65528 × "y">}` (plaintext exactly one 64 KiB chunk)
- `empty.age`: `{}`

Each file holds a grease stanza next to the X25519 one, as age writes it.
