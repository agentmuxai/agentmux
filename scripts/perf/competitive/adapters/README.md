# Adapters

One file per product, `<adapter>.mjs`, with a default export that has the methods in `core/adapter.mjs` (`ADAPTER_METHODS`
says what each does). `core/adapter.mjs` loads it by the name in `config/products.json` and refuses an incomplete one.
The core knows no product by name.

To add a product:

1. Read its terms and write the record in `config/products.json`: the status (`allowed`, `allowed-with-conditions`,
   `restricted` or `unread`), the date read, the addresses read, and conditions as plain sentences. A clause is never quoted
   there; the reading goes in the spec's section 7. A product that is `unread` or `restricted` cannot run.
2. Add the adapter file. The harness calls `locate`, `install`, `version`, `settings`, `launch`, `ready`, `processTree`,
   `session` and `stop`, in that order, and `uninstall` at the end of a campaign.
3. Add its entry to `config/products.json` with `publish: false`. Only a person sets `publish` to true.
