# Interfaces and associated declarations

**Compatibility can be inferred. Intent must be declared.** Matching methods alone never establish conformance. Use an explicit `extend ... as ...` implementation. A type can have one implementation for a given interface instantiation. Imported names cannot silently select another implementation.

## Instance behavior

```panda
interface Printable
  fn text() -> String

extend User as Printable
  fn text() -> String => @name

fn render(_ item: Printable) -> String => item.text()
fn render_typed[T: Printable](_ item: T) -> String => item.text()
```

- `Printable` in a value position denotes an interface value. Different concrete values can inhabit `Array[Printable]`. No `dyn` marker is required. Dynamic dispatch or boxing may be needed.
- `T: Printable` preserves the concrete type and supports specialization. Optimizations may eliminate dispatch or boxing. A static cost guarantee still needs a verified contract.
- **Same value, different views.** `(order as CacheKey).key()` and `(order as PartitionKey).key()` select distinct implementations. `order.key()` names an ordinary method. `order.CacheKey` can remain ordinary field access. A view grants no additional mutation permission.
- A generic bound with one matching member supplies its interface view. Multiple applicable declarations require disambiguation. An expected return type, failure set or argument value cannot select an implementation.
- Implementations preserve labels, access modes and value contracts. Follow the [contract compatibility rules](contracts.md#compatibility-and-diagnostics). [Capability encapsulation](effects.md) has a dedicated bound check.

### Executable instance views

Use `value as Interface` to create an interface value. Implementations belong to the module defining the concrete type. An implementation is visible wherever both declarations are visible. Methods in the implementation have no separate visibility modifier. A direct call to a missing ordinary method reports accessible `interfaceCandidates` without choosing one.

With `alias Face = Label`, the spellings `book as Face`, `T: Face` and `extend Book as Face` all refer to `Label`. Implementing both spellings is a duplicate. An alias cannot own methods or turn a type-level interface into a runtime value. A capability alias keeps the original requirement and implementation ceiling. Selecting an alias never grants a capability.

The compiler checks associated bindings at the visibility shared by the concrete type and the underlying interface. A private alias for a public interface cannot hide a private associated type in a public implementation. Public bounds and implementation identities use the resolved interface. Reference queries keep the name used at each source position.

```panda
interface Label
  fn label() -> String

type User
  name: String

extend User as Label
  fn label() -> String => @name

fn show(_ item: Label) -> String => item.label()

fn main()
  uses Console

  let user = User(name: "Ada")
  do print(show(user as Label))
```

The linked program implements dynamic selection through a tagged value and checked dispatch over the known implementations. The representation is private to the compiler. A view follows value semantics. A `mut` view can call a `!` method. On success it commits the updated payload to the view. Copies of that view and the original concrete binding retain their own values. An immutable view or a temporary conversion cannot be used as a writable receiver.

The [runtime tests](../../tests/cli.rs) cover independent views with conflicting method names, heterogeneous return branches and mutation with rollback. [Module tests](../../tests/projects/modules.rs) cover imports, visibility, API documentation and inspection.

## Type-level behavior

```panda
interface type Parsable
  errors Error

  fn parse(_ text: String) -> Self
    fails Error

extend type Color as Parsable
  errors Error = ColorError

  fn parse(_ text: String) -> Color
    fails Error

    try parse_color(text)

fn parse_value[T: Parsable](_ text: String) -> T
  fails T.Error

  try T.parse(text)
```

`extend type` attaches functions such as `User.register(...)` to a type. `interface type` constrains such behavior through a generic parameter. There is no instance receiver, `@` or receiver `!` in those methods. A type-level interface alone provides neither a runtime value nor a concrete implementation to call.

`Self` denotes the concrete implementing type. The compiler binds it. Returning `String` from the implementation above violates the contract even if the underlying representation of `Color` is a string. `parse_value[Color]` returns `Color` and can fail with `ColorError`. Generic code checks the declared bound before specialization.

`T: Factory` binds one interface to a type parameter. An argument may supply the concrete type or the call can select it with `make[User](...)`. The compiler checks the generic body with an opaque `T`, then specializes the selected interface calls. A narrower implementation failure set preserves the result expected by the generic body. Supplying a type with an ordinary method of the same name does not satisfy the bound.

```panda
interface type Factory
  fn make(_ text: String) -> Self

type Name
  text: String

extend type Name as Factory
  fn make(_ text: String) -> Self => Name(text: text)

fn from_text[T: Factory](_ text: String) -> T => T.make(text)
```

The [project tests](../../tests/projects/modules.rs) exercise `from_text[Name]("Ada")` across a module boundary. `inspect` reports the qualified `bounds` on the function and `typeLevel` on both the interface and its implementation.

Encoding uses an instance interface. Decoding uses a type-level interface that constructs `Self`. Each direction requires its own explicit implementation, either handwritten or [derived](derivation.md). The [JSON contract](programs.md#json) preserves field labels, constructor order and validation independently of incoming key order.

## Associated declarations

**Parameters express choices. Associated types express dependencies.** A caller chooses `Array[User]`. Once a collection implementation is fixed, its element type is fixed as well.

```panda
interface Collection
  alias Item

  fn get(_ index: Int) -> Option[Item]

extend UserList as Collection
  alias Item = User

  fn get(_ index: Int) -> Option[User] => @lookup(index: index)

fn first[C: Collection](_ items: C) -> Option[C.Item]
  items.get(0)
```

| Requirement | Implementation | Meaning |
| --- | --- | --- |
| `alias Item` | `alias Item = User` | A type chosen by this implementation |
| `errors Error` | `errors Error = SyntaxError, Invalid[Port]` | The implementation's recoverable failure set |
| `effects Access within Network` | `effects Access = Network` | An effect set bounded by the interface |

Bind associated members explicitly. Resolve projections by interface identity. A repeated name such as `T.Error` must identify a single bound or require an explicit interface view. Substitution retains type identity, effects and errors. Reject unresolved associated members in value positions. Associated `restrictions` are deferred. Syntax for binding associated members on erased interface values, general `Self` use on such values and multiple concurrent generic bounds remains open.

An interface with associated declarations is currently available as a generic bound. Write its associated names before the method list. An implementation supplies every binding exactly once and preserves its kind. For `C: Collection`, `C.Item` denotes the chosen value type. For `T: Parsable`, `T.Error` is a failure set in `fails T.Error` or `Result[T, T.Error]`. A failure set cannot be used as a field type. Two independent parameters constrained by the same interface can have different associated types and error sets.

`panda inspect` shows each associated declaration under `associated`. An implementation includes the resolved type, expanded failure set or bounded effect set. Write `effects Access = ()` for an implementation with no external requirements. A public binding cannot expose a less visible type. The [three-host examples](../../tests/cli.rs) combine collection lookup, type-level parsing and propagation to the caller.
