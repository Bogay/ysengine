**A gay-server handler no longer goes on after its deadline.** A `sleep` longer than the time left ends
at the deadline, and now and then its answer came just before the timeout: a background job past its
`deadline-ms` could end as done, or a request run the code after its sleep. Now the answer is
dropped, and the job fails or the request gets its 504.
