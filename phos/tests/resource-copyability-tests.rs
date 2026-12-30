use std::fs;

use phos::driver::Driver;

use super::codegen_tests::unique_cache;

const SIMULATED_HANDLE: &str = r#"
type FileHandle all:
    fd Int
    closed Bool

def FileHandle.__before_free__(self!mut):
    if not self.closed:
        print(f"free:{self.fd}")
        self.closed = true

def FileHandle.close(self!take) -> Result[None, Str]:
    if self.closed:
        return Err("already closed")
    print(f"close:{self.fd}")
    self.closed = true
    return None

def FileHandle.duplicate(self) -> Result[FileHandle, Str]:
    if self.closed:
        return Err("closed")
    return FileHandle(fd=self.fd + 100, closed=false)

def open_handle(fd Int) -> FileHandle:
    return FileHandle(fd=fd, closed=false)
"#;

fn run_dev_and_prod(tag: &str, files: &[(&str, &str)], expected_stdout: &str) {
    let dir = unique_cache(tag);
    let cache = dir.join("cache");
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("phos.toml"),
        "[package]\nname = \"res_copy_test\"\nnamespace = \"test/res_copy\"\n",
    )
    .unwrap();
    for (name, src) in files {
        let p = proj.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, src).unwrap();
    }
    let driver = Driver::with_cache_dir(cache).unwrap();
    let entry = proj.join("main.phos");
    for prod in [false, true] {
        let (out, _) = driver
            .run(&entry, prod)
            .unwrap_or_else(|e| panic!("[{tag} prod={prod}] failed:\n{}", e.render()));
        assert!(
            out.status.success(),
            "[{tag} prod={prod}] exit={:?}\nstderr:\n{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout, expected_stdout, "[{tag} prod={prod}] stdout");
    }
    let _ = fs::remove_dir_all(&dir);
}

fn check_fails(tag: &str, files: &[(&str, &str)]) -> String {
    let dir = unique_cache(tag);
    let cache = dir.join("cache");
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(
        proj.join("phos.toml"),
        "[package]\nname = \"res_copy_fail\"\nnamespace = \"test/res_copy_fail\"\n",
    )
    .unwrap();
    for (name, src) in files {
        let p = proj.join(name);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, src).unwrap();
    }
    let driver = Driver::with_cache_dir(cache).unwrap();
    let res = driver.check(&proj.join("main.phos"));
    let _ = fs::remove_dir_all(&dir);
    let err = match res {
        Ok(_) => panic!("[{tag}] expected compile failure, but check succeeded!"),
        Err(e) => e.render(),
    };
    assert!(
        !err.contains("panicked"),
        "[{tag}] compiler panicked:\n{err}"
    );
    err
}

#[test]
fn rejects_direct_copy_and_read_borrow_copies_of_handle() {
    // 1. Direct !copy on owned handle
    let err = check_fails(
        "rc_direct",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}\ndef main():\n    handle := open_handle(1)\n    dup := handle!copy\n    print(dup.fd)\n"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle") && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 2. !copy via !read parameter (implicit default !read)
    let err = check_fails(
        "rc_read_param",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}\ndef bad(handle FileHandle) -> FileHandle:\n    return handle!copy\ndef main():\n    handle := open_handle(1)\n    bad(handle)\n"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle") && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 3. !copy via explicit !read parameter and !read alias
    let err = check_fails(
        "rc_explicit_read",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}\ndef bad(handle FileHandle!read) -> FileHandle:\n    alias := handle!read\n    return alias!copy\ndef main():\n    handle := open_handle(1)\n    bad(handle)\n"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle") && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 4. !copy on self (self!read)
    let err = check_fails(
        "rc_self_read",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}\ndef FileHandle.bad_clone(self) -> FileHandle:\n    return self!copy\ndef main():\n    handle := open_handle(1)\n    handle.bad_clone()\n"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle") && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 5. !copy on !read method return
    let err = check_fails(
        "rc_read_return",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Wrapper all:
    handle FileHandle

def Wrapper.peek(self) -> FileHandle!read:
    return self.handle

def main():
    wrapper := Wrapper(handle=open_handle(2))
    borrowed := wrapper.peek()
    copied := borrowed!copy
    print(copied.fd)
"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle") && err.contains("__before_free__"),
        "got:\n{err}"
    );
}

#[test]
fn rejects_recursive_struct_enum_optional_result_and_container_copies_with_path() {
    // 1. Deeply nested struct path: App.session -> Session.conn -> Connection.handle -> FileHandle
    let err = check_fails(
        "rc_nested_struct",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Connection all:
    handle FileHandle

type Session all:
    conn Connection

type App all:
    session Session

def main():
    app := App(session=Session(conn=Connection(handle=open_handle(1))))
    other := app!copy
    print(other.session.conn.handle.fd)
"
            ),
        )],
    );
    assert!(
        err.contains("App.session")
            && err.contains("Session.conn")
            && err.contains("Connection.handle")
            && err.contains("FileHandle")
            && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 2. Enum variant holding handle (even when runtime value is the empty variant!)
    let err = check_fails(
        "rc_enum_variant",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type HandleState one:
    Closed
    Open(handle FileHandle)

def main():
    state := HandleState.Closed
    dup := state!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err.contains("HandleState.Open")
            && err.contains("FileHandle")
            && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 3. Enum with `from` error containing handle
    let err = check_fails(
        "rc_enum_from_err",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type IoErr all:
    handle FileHandle

type AppErr one:
    from IoErr
    Other(msg Str)

def main():
    err_val := AppErr.Other(\"msg\")
    dup := err_val!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err.contains("AppErr")
            && err.contains("IoErr.handle")
            && err.contains("FileHandle")
            && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // 4. Optional `FileHandle?` and smart-casted `!copy`
    let err = check_fails(
        "rc_optional",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    opt FileHandle? := Some(open_handle(3))
    dup := opt!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err.contains("FileHandle?")
            && err.contains("FileHandle")
            && err.contains("__before_free__"),
        "got:\n{err}"
    );

    let err_smart = check_fails(
        "rc_optional_smart_cast",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    opt FileHandle? := Some(open_handle(3))
    if opt != None:
        dup := opt!copy
        print(dup.fd)
"
            ),
        )],
    );
    assert!(
        err_smart.contains("FileHandle") && err_smart.contains("__before_free__"),
        "got:\n{err_smart}"
    );

    // 5. Result Ok side AND Err side
    let err_ok = check_fails(
        "rc_result_ok",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    res Result[FileHandle, Str] := Ok(open_handle(4))
    dup := res!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err_ok.contains("Result")
            && err_ok.contains(".Ok")
            && err_ok.contains("FileHandle")
            && err_ok.contains("__before_free__"),
        "got:\n{err_ok}"
    );

    let err_err = check_fails(
        "rc_result_err",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    res Result[Int, FileHandle] := Ok(7)
    dup := res!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err_err.contains("Result")
            && err_err.contains(".Err")
            && err_err.contains("FileHandle")
            && err_err.contains("__before_free__"),
        "got:\n{err_err}"
    );

    // 6. Containers: List[FileHandle], Map[Str, FileHandle], for-loop !copy
    let err_list = check_fails(
        "rc_list",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    items List[FileHandle] := [open_handle(5)]
    copied := items!copy
    print(len(copied))
"
            ),
        )],
    );
    assert!(
        err_list.contains("List")
            && err_list.contains("FileHandle")
            && err_list.contains("__before_free__"),
        "got:\n{err_list}"
    );

    let err_map = check_fails(
        "rc_map",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    table Map[Str, FileHandle] := {{\"key\": open_handle(6)}}
    copied := table!copy
    print(len(copied))
"
            ),
        )],
    );
    assert!(
        err_map.contains("Map")
            && err_map.contains(".Value")
            && err_map.contains("FileHandle")
            && err_map.contains("__before_free__"),
        "got:\n{err_map}"
    );

    let err_map_key = check_fails(
        "rc_map_key",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    table Map[FileHandle, Int] := {{}}
    copied := table!copy
    print(len(copied))
"
            ),
        )],
    );
    assert!(
        err_map_key.contains("Map")
            && err_map_key.contains(".Key")
            && err_map_key.contains("FileHandle")
            && err_map_key.contains("__before_free__"),
        "got:\n{err_map_key}"
    );

    let err_index = check_fails(
        "rc_list_index",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    items List[FileHandle] := [open_handle(5)]
    copied := items[0]!copy
    print(copied.fd)
"
            ),
        )],
    );
    assert!(
        err_index.contains("FileHandle") && err_index.contains("__before_free__"),
        "got:\n{err_index}"
    );

    let err_for = check_fails(
        "rc_for_map",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def main():
    table Map[Str, FileHandle] := {{\"key\": open_handle(6)}}
    for key, val in table:
        dup := val!copy
        print(key, dup.fd)
"
            ),
        )],
    );
    assert!(
        err_for.contains("FileHandle") && err_for.contains("__before_free__"),
        "got:\n{err_for}"
    );
}

#[test]
fn rejects_generic_containers_unbounded_generics_and_clone_calls() {
    // 1. Concrete generic struct Box[FileHandle] and nested Box[Box[FileHandle]]
    let err_box = check_fails(
        "rc_generic_box",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Box[Item] all:
    item Item

def main():
    inner := Box(item=open_handle(1))
    outer := Box(item=inner!take)
    dup := outer!copy
    print(dup.item.item.fd)
"
            ),
        )],
    );
    assert!(
        err_box.contains("Box[Box[FileHandle]].item")
            && err_box.contains("Box[FileHandle].item")
            && err_box.contains("FileHandle")
            && err_box.contains("__before_free__"),
        "got:\n{err_box}"
    );

    // 2. Concrete generic enum MaybeBox[FileHandle]
    let err_enum = check_fails(
        "rc_generic_enum",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type MaybeBox[Item] one:
    Empty
    Full(val Item)

def main():
    maybe MaybeBox[FileHandle] := MaybeBox.Empty
    dup := maybe!copy
    print(dup)
"
            ),
        )],
    );
    assert!(
        err_enum.contains("MaybeBox[FileHandle].Full")
            && err_enum.contains("FileHandle")
            && err_enum.contains("__before_free__"),
        "got:\n{err_enum}"
    );

    // 3. Explicit [Item Clone] generic function called with Session wrapping FileHandle
    let err_explicit_gen = check_fails(
        "rc_gen_explicit_clone",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Session all:
    handle FileHandle

def clone_it[Item Clone](value Item) -> Item:
    return value!copy

def main():
    session := Session(handle=open_handle(9))
    copied := clone_it(session)
    print(copied.handle.fd)
"
            ),
        )],
    );
    assert!(
        err_explicit_gen.contains("clone_it")
            && err_explicit_gen.contains("Session.handle")
            && err_explicit_gen.contains("FileHandle")
            && err_explicit_gen.contains("__before_free__"),
        "got:\n{err_explicit_gen}"
    );

    // 4. Structurally inferred Clone generic function called with FileHandle
    let err_inferred_gen = check_fails(
        "rc_gen_inferred_clone",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def dup[Item](value Item) -> Item:
    return value!copy

def main():
    handle := open_handle(10)
    copied := dup(handle)
    print(copied.fd)
"
            ),
        )],
    );
    assert!(
        err_inferred_gen.contains("dup")
            && err_inferred_gen.contains("FileHandle")
            && err_inferred_gen.contains("__before_free__"),
        "got:\n{err_inferred_gen}"
    );

    // 5. Unbounded generic copying List[Item] without Clone proof
    let err_unbounded = check_fails(
        "rc_gen_unbounded",
        &[(
            "main.phos",
            r#"
def bad_list_copy[Item](items List[Item]) -> List[Item]:
    return items!copy

def main():
    print(len(bad_list_copy([1, 2])))
"#,
        )],
    );
    assert!(
        err_unbounded.contains("List[Item]") && err_unbounded.contains("Clone"),
        "got:\n{err_unbounded}"
    );

    // 5b. Generic struct with concrete resource field & generic !read method return & non-generic struct holding Box[FileHandle]
    let err_mixed_gen = check_fails(
        "rc_gen_mixed_resource",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Tracked[Item] all:
    item Item
    handle FileHandle

def main():
    tracked := Tracked(item=42, handle=open_handle(1))
    dup := tracked!copy
    print(dup.item)
"
            ),
        )],
    );
    assert!(
        err_mixed_gen.contains("Tracked[int].handle")
            && err_mixed_gen.contains("FileHandle")
            && err_mixed_gen.contains("__before_free__"),
        "got:\n{err_mixed_gen}"
    );

    let err_gen_peek = check_fails(
        "rc_gen_peek_read",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Box[Item] all:
    item Item

def Box.peek(self) -> Item!read:
    return self.item

def main():
    boxed := Box(item=open_handle(1))
    borrowed := boxed.peek()
    copied := borrowed!copy
    print(copied.fd)
"
            ),
        )],
    );
    assert!(
        err_gen_peek.contains("FileHandle") && err_gen_peek.contains("__before_free__"),
        "got:\n{err_gen_peek}"
    );

    let err_struct_of_gen = check_fails(
        "rc_struct_of_gen",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Box[Item] all:
    item Item

type Holder all:
    boxed Box[FileHandle]

def main():
    holder := Holder(boxed=Box(item=open_handle(1)))
    copied := holder!copy
    print(copied.boxed.item.fd)
"
            ),
        )],
    );
    assert!(
        err_struct_of_gen.contains("Holder.boxed")
            && err_struct_of_gen.contains("Box[FileHandle].item")
            && err_struct_of_gen.contains("FileHandle")
            && err_struct_of_gen.contains("__before_free__"),
        "got:\n{err_struct_of_gen}"
    );

    // 6. Generic struct method copying unbounded Item
    let err_method = check_fails(
        "rc_gen_method_unbounded",
        &[(
            "main.phos",
            r#"
type Box[Item] all:
    item Item

def Box.copy_item(self) -> Item:
    return self.item!copy

def main():
    boxed := Box(item=1)
    print(boxed.copy_item())
"#,
        )],
    );
    assert!(
        err_method.contains("Item") && err_method.contains("Clone"),
        "got:\n{err_method}"
    );
}

#[test]
fn rejects_transitive_cross_module_resource_copy_and_allows_copyable_cross_module() {
    let low = SIMULATED_HANDLE;
    let mid = r#"
from .low import FileHandle, open_handle

type Session all:
    handle FileHandle

type Point all:
    coord_x Int
    coord_y Int

def open_session(fd Int) -> Session:
    return Session(handle=open_handle(fd))

def make_point(coord_x Int, coord_y Int) -> Point:
    return Point(coord_x=coord_x, coord_y=coord_y)
"#;

    // Transitive non-copyable: main only imports mid (not low)
    let err = check_fails(
        "rc_xmod_fail",
        &[
            ("low.phos", low),
            ("mid.phos", mid),
            (
                "main.phos",
                r#"
import .mid

def main():
    session := mid:open_session(11)
    copied := session!copy
    print(copied.handle.fd)
"#,
            ),
        ],
    );
    assert!(
        err.contains("Session.handle")
            && err.contains("FileHandle")
            && err.contains("__before_free__"),
        "got:\n{err}"
    );

    // Positive counter-test: copyable cross-module type works, and non-copyable uses !take
    run_dev_and_prod(
        "rc_xmod_ok",
        &[
            ("low.phos", low),
            ("mid.phos", mid),
            (
                "main.phos",
                r#"
import .mid

def consume(session mid:Session!take) -> Result[None, Str]:
    session.handle.close()?
    return None

def main():
    point := mid:make_point(3, 4)
    point2 := point!copy
    print(point2.coord_x + point2.coord_y)
    session := mid:open_session(12)
    consume(session!take) || None
"#,
            ),
        ],
        "7\nclose:12\n",
    );
}

#[test]
fn rejects_implicit_copies_in_start_snapshots_and_special_types() {
    // `start:` in nested `if` implicitly copies owned inner-scope handle
    let err_start = check_fails(
        "rc_start_snapshot",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def inspect(handle FileHandle):
    print(handle.fd)

def main():
    if true:
        handle := open_handle(3)
        start:
            inspect(handle)
"
            ),
        )],
    );
    assert!(
        err_start.contains("start:")
            && err_start.contains("FileHandle")
            && err_start.contains("__before_free__"),
        "got:\n{err_start}"
    );

    // `start:` inside a consuming match arm would copy the owned inner handle
    let err_start_match = check_fails(
        "rc_start_match_snapshot",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
def inspect(handle FileHandle):
    print(handle.fd)

def main():
    opt FileHandle? := Some(open_handle(3))
    match opt!take:
        Some(inner):
            start:
                inspect(inner)
        None:
            print(\"none\")
"
            ),
        )],
    );
    assert!(
        err_start_match.contains("start:")
            && err_start_match.contains("FileHandle")
            && err_start_match.contains("__before_free__"),
        "got:\n{err_start_match}"
    );

    // Empty struct and newtype with `__before_free__` cannot copy
    let err_empty = check_fails(
        "rc_empty_drop",
        &[(
            "main.phos",
            r#"
type Token all

def Token.__before_free__(self!mut):
    print("drop token")

def main():
    token := Token()
    copied := token!copy
    print(copied)
"#,
        )],
    );
    assert!(
        err_empty.contains("Token") && err_empty.contains("__before_free__"),
        "got:\n{err_empty}"
    );

    let err_newtype = check_fails(
        "rc_newtype_drop",
        &[(
            "main.phos",
            r#"
type RawFd Int

def RawFd.__before_free__(self!mut):
    print(self.value)

def main():
    raw_fd := RawFd(7)
    copied := raw_fd!copy
    print(copied.value)
"#,
        )],
    );
    assert!(
        err_newtype.contains("RawFd") && err_newtype.contains("__before_free__"),
        "got:\n{err_newtype}"
    );

    // Unprovable copyability (empty untyped list literal)
    let err_unprovable = check_fails(
        "rc_unprovable",
        &[(
            "main.phos",
            r#"
def main():
    items := []
    copied := items!copy
    print(len(copied))
"#,
        )],
    );
    assert!(
        err_unprovable.contains("nicht nachgewiesen") || err_unprovable.contains("nicht kopierbar"),
        "got:\n{err_unprovable}"
    );
}

#[test]
fn positive_handle_lifecycle_duplicate_take_and_copyable_counterparts_run_cleanly() {
    run_dev_and_prod(
        "rc_positive",
        &[(
            "main.phos",
            &format!(
                "{SIMULATED_HANDLE}
type Box[Item] all:
    item Item

type MaybeBox[Item] one:
    Empty
    Full(val Item)

type Session all:
    handle FileHandle

type Point all:
    coord_x Int
    coord_y Int

type Node all:
    value Int
    children List[Node]

type Signal all

type UserId Int

def inspect_handle(handle FileHandle):
    print(f\"read:{{handle.fd}}\")

def take_session(session Session!take) -> Result[None, Str]:
    session.handle.close()?
    return None

def dup_generic[Item](value Item) -> Item:
    return value!copy

def run_top_level_start(handle FileHandle):
    start:
        inspect_handle(handle)

def run_nested_start_copyable():
    if true:
        local_pt := Point(coord_x=7, coord_y=8)
        start:
            print(local_pt.coord_x + local_pt.coord_y)

def main():
    # 1. Resource ownership: !read, explicit duplicate(self), !take, close(self!take)
    handle := open_handle(1)
    inspect_handle(handle)
    handle2 := handle.duplicate() || open_handle(999)
    print(f\"dup:{{handle2.fd}}\")
    session := Session(handle=handle!take)
    take_session(session!take) || None

    # 2. Resource inside generic Box, Optional, List (no copy, only borrow & take)
    boxed := Box(item=handle2!take)
    inspect_handle(boxed.item)
    opt FileHandle? := Some(open_handle(2))
    match opt:
        Some(inner):
            inspect_handle(inner)
        None:
            print(\"none\")
    handles List[FileHandle] := [open_handle(3)]
    for item in handles:
        inspect_handle(item)
    # Function-top-level start and wait only borrow, no implicit copy!
    wait:
        inspect_handle(boxed.item)
    run_top_level_start(boxed.item)

    # 3. Positive copyable counterparts: structs, recursive Node, Box, MaybeBox, containers, start snapshot
    pt := Point(coord_x=10, coord_y=20)
    pt_copy := dup_generic(pt)
    b_pt := Box(item=pt!copy)
    b_pt2 := b_pt!copy
    m_pt MaybeBox[Point] := MaybeBox.Full(pt_copy!take)
    m_pt2 := m_pt!copy
    pts List[Point] := [b_pt2.item!copy]
    got_pt := pts[0]!copy
    tree := Node(value=5, children=[Node(value=6, children=[])])
    tree2 := tree!copy
    sig := Signal()
    sig2 := sig!copy
    uid := UserId(42)
    uid2 := uid!copy
    run_nested_start_copyable()
    print(got_pt.coord_x, tree2.value, uid2.value, m_pt2 == m_pt, sig2 == sig)
"
            ),
        )],
        "read:1\ndup:101\nclose:1\nread:101\nread:2\nread:3\nread:101\nread:101\n15\n10 5 42 true true\nfree:3\nfree:2\nfree:101\n",
    );
}
