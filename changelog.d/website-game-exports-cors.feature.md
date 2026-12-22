**The website serves game exports to any origin.** `website/public/_headers` adds
`Access-Control-Allow-Origin: *` under `/apps/` and `/examples/`, so a launcher there (Gatehouse)
can run games in sandboxed frames. docs/sharing.md says which servers a launcher on a page needs
CORS from.
