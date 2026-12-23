# Contributing

Thank you for looking. The project is small on purpose: one person should be able to hold it in their head.

## Set up

```console
$ cargo run -- demo          # see it work
$ make test lint docs-check  # what CI runs on every change
```

`make lint` also needs `cfn-lint` and Terraform 1.9 or later. `make test-aws` needs those, `cargo-zigbuild`, `ziglang` and the Python packages in `tests/aws/requirements.txt`.

## Before you open a pull request

- **Add a test for each promise.** If the README or a page in `docs/` says it, a test should fail when it stops being true.
- **Never fail in silence.** If the code meets something it cannot handle, it refuses with a reason, or holds the event. It does not skip.
- **Keep the judge pure.** `crates/judge` has no files, network or clock.
- **Only made-up logs.** No real account IDs, addresses or records, from an employer, a customer or yourself. Use `111122223333` and `203.0.113.0/24`.
- **Link public rules, do not copy them.** They have their own license. Rules in `rules/` are written for this project.

## Changing the record format

People build on the ledger. A change that would break a reader of `streamgauge.commit/1` needs a new number, a new schema in `spec/`, and a reader that understands both.

## License

By contributing you agree that your work is under [Apache 2.0](LICENSE).
