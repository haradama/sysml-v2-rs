# sysmlv2-interchange

Standard JSON interchange (KerML clause 10.4): every property a model
stores and the derived ones worked out from it -- ownership, naming, the
inheritance closure, imports, and what each metaclass derives of its own
-- with reified memberships down to
`ParameterMembership`/`SubjectMembership`/`StateSubactionMembership`/...
with visibility and kind, one root namespace per file, deterministic
UUIDs; resolved whole-library round-trip tested.

```rust
let json = sysml_interchange::to_json(&model);
let (rebuilt, roots) = sysml_interchange::from_json(&json)?;
```

The identities are deterministic UUIDs. In a standard library package
they are the ones KerML 9.1 makes normative -- the ones the official
serialization of the library carries, all 405 277 of which are derived
again by this crate's tests -- so a document names `ScalarValues::Real`
as any other tool's does. Elsewhere they are derived from the ownership
path, so the same model exported twice is the same document, and a diff
between two exports is a diff between two models.

An element read from a document keeps the `elementId` the document gave
it and is written back under it; `from_json_identified` hands back the
identifiers of the memberships as well, which a model holds as edges and
has nowhere to keep.

## Part of

[sysml-v2-rs](https://github.com/haradama/sysml-v2-rs) -- Rust libraries
for SysML v2. See the workspace README for how the crates fit together
and what has been validated against the official corpus.

## License

MIT OR Apache-2.0.
