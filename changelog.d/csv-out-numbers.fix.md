**`table-csv-out` writes numbers that read back the same.** `1.0` was written as `1` and came back
as a whole number, and very big or small ones (`1e300`) came back as text. They are written as
`1.0` and `1e300` now ([docs/table.md](docs/table.md)).
