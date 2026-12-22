**gay-server closes connections that send nothing.** A client that connected over HTTP and never
sent a byte kept its connection open for good; it now gets the same 10 seconds as one that is slow
with its headers.
