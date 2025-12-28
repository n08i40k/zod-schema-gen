# zod-schema-gen

Generate TypeScript Zod v4 schemas from Protocol Buffer (.proto) files. The binary name is
`web-schema-gen` to match existing usage.

## Features

- Converts messages, enums, and service RPCs into Zod schemas and inferred types.
- Supports comment-driven directives for profiles, overrides, imports, and skips.
- Flattens nested messages/enums into top-level definitions to keep output stable.
- Writes output next to .proto files or to a separate directory.

## Install

```sh
cargo install zod-schema-gen
```

For local builds:

```sh
cargo install --path .
```

## Usage

```sh
zod-schema-gen --proto-dir ./proto --out-dir ./schema --profile web
```

### Options

- `--proto-dir <path>`: Root directory with .proto files (default: `./proto`).
- `--out-dir <path>`: Output directory for generated files (default: alongside proto).
- `--flat-paths`: Replace nested folders with dots inside the output directory.
- `--profile <name>`: Profile name to use from comment directives.
- `--skip-msg <ident>`: Skip schema generation for a message (repeatable).
- `--skip-rpc <service>:<rpc>`: Skip schema generation for a specific RPC (repeatable).
- `--override <ident>:<expr>`: Replace a type with a custom Zod expression (repeatable).
- `--import <ident>:<module>`: Import schema for an external type (repeatable).
- `--unwrap <ident>`: Unwrap message if it contains only one field (repeatable).

## Comment Directives (Code Comment Examples)

Directive comments are read from the leading comment blocks at the very top of a `.proto` file
(before `syntax = "proto3";`). Each `@profile` starts a new directive block. The profile named
`all` always applies.

```proto
/** @profile web
  * @skip message Snowflake
  * @skip rpc Products GetForGiveaway
  * @override Ident z.string()
  * @import ProductId "./core.products.v1"
  * @unwrap GetAllReply
  */
```

Another example with a profile that always applies:

```proto
/** @profile all
  * @unwrap SellerId
  * @unwrap GetAllReply
  */
```

Notes:

- `@import` expects a module path as a string literal, including quotes.
- `@override` targets should be a single Zod expression (no spaces).
- `@skip rpc` uses `@skip rpc <Service> <Rpc>` syntax, while the CLI uses
  `--skip-rpc <Service>:<Rpc>`.

## Output

Generated files import Zod v4 and emit `...Schema` constants plus inferred types.

```ts
export const ProductIdSchema = z.number().int();
export type ProductId = z.infer<typeof ProductIdSchema>;
```

## License

MIT. See `LICENSE`.
