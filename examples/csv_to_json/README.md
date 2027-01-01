# CSV to JSON

Convert a complete UTF-8 [CSV](../../sdk/csv/README.md) document from standard input to one JSON array. Each field stays a string, including numbers with leading zeros. With no options, the result contains one array per row.

```sh
printf 'name,code\n"熊,猫",007\n' | panda run examples/csv_to_json --locked
```

```json
[["name","code"],["熊,猫","007"]]
```

Use `--header` to read the first row as property names. Each data row must have exactly one field for each name. Names must be nonempty and unique. A header alone produces an empty array.

```sh
panda run examples/csv_to_json --locked -- --header < examples/csv_to_json/orders.csv
```

```json
[{"order":"001","name":"熊猫","note":"blue, green"},{"order":"002","name":"Ada","note":"first\nsecond"}]
```

Input and JSON output are each limited to 16 MiB. CSV allows at most 65,535 rows and fields combined. Invalid input or oversized output produces a failing exit status and a diagnostic on standard error. The program emits JSON only after the entire conversion succeeds.
