//! What answers to a name other than its own.
//!
//! A feature that declares no name of its own answers to the name of
//! what it redefines, so one declaration can have several homes:
//! `part l : Logical { part :>> component; }` gives `component` a second
//! one, and `l.component` names that. A rename that stops at the
//! declaration leaves every mention of the others standing, which is
//! what [`Workspace::named_after`] is asked to prevent.

use sysml_semantics::Workspace;

fn resolved(text: &str) -> Workspace {
    let mut ws = Workspace::default();
    ws.add_file("a.sysml", text);
    ws.resolve_all();
    ws
}

fn named(ws: &Workspace, qualified: &str) -> sysml_model::ElementId {
    ws.model()
        .ids()
        .find(|&id| ws.qualified_name_of(id) == qualified)
        .unwrap_or_else(|| panic!("no element called `{qualified}`"))
}

/// One redefinition borrows the name, and so does a redefinition of
/// that: the answer is the whole chain and not the first step of it.
///
/// This is the part that has to be walked rather than scanned for. It
/// must not be walked by scanning the whole model once per step, which on
/// a model with the standard library in it is costly per step -- in the
/// rename an editor is waiting on.
#[test]
fn a_chain_of_redefinitions_all_answer_to_the_one_name() {
    let ws = resolved(
        "package P {\n\
         \tpart def Base { part component; }\n\
         \tpart def Middle :> Base { part :>> component; }\n\
         \tpart def Leaf :> Middle { part :>> component; }\n\
         }\n",
    );
    let base = named(&ws, "P::Base::component");
    let heirs = ws.named_after(base);
    // They declare no name, so what tells them apart is what owns them:
    // each is spelled by the name it borrows, under its own owner.
    let mut spelled: Vec<String> = heirs.iter().map(|&it| ws.qualified_name_of(it)).collect();
    spelled.sort();
    assert_eq!(spelled, ["P::Leaf::component", "P::Middle::component"]);
}

/// A redefinition that declares a name of its own is its own name from
/// there on, and so is anything that redefines *it*.
#[test]
fn a_redefinition_that_names_itself_ends_the_chain() {
    let ws = resolved(
        "package P {\n\
         \tpart def Base { part component; }\n\
         \tpart def Middle :> Base { part named :>> component; }\n\
         \tpart def Leaf :> Middle { part :>> named; }\n\
         }\n",
    );
    let base = named(&ws, "P::Base::component");
    assert_eq!(ws.named_after(base), []);
}

/// A feature that redefines more than one thing answers to the first of
/// them alone, so renaming the second leaves it standing.
#[test]
fn only_the_first_of_several_redefinitions_lends_its_name() {
    let ws = resolved(
        "package P {\n\
         \tpart def Base { part driver; part driver_b; }\n\
         \tpart def Sub :> Base { part :>> driver :>> driver_b; }\n\
         }\n",
    );
    let first = named(&ws, "P::Base::driver");
    let second = named(&ws, "P::Base::driver_b");
    assert_eq!(ws.named_after(first).len(), 1, "it goes by `driver`");
    assert_eq!(ws.named_after(second), [], "and not by `driver_b`");
}

/// A feature nothing borrows from lends its name to nobody, and asking
/// is not an error.
#[test]
fn a_name_nothing_borrows_is_answered_by_nothing() {
    let ws = resolved("package P { part def Base { part alone; } }\n");
    assert_eq!(ws.named_after(named(&ws, "P::Base::alone")), []);
}

/// `::>` borrows no name, as `:>>` does: KerML's `namingFeature()` is
/// what a feature redefines, and SysML adds what a variant, a perform and
/// a constraint a requirement holds reference -- and nothing else. A
/// variant that references `hub` answers to its name.
#[test]
fn only_a_variant_s_reference_borrows_the_name() {
    let ws = resolved(
        "package P {\n\
         \tpart def Wheel;\n\
         \tpart def Car { part hub : Wheel; ref part ::> hub; }\n\
         \tpart def Choice { part hub : Wheel; variation part v : Wheel { variant ::> hub; } }\n\
         }\n",
    );
    let hub = named(&ws, "P::Car::hub");
    assert_eq!(
        ws.named_after(hub),
        [],
        "the reference that refers to `hub` answers to no name"
    );
    let chosen = named(&ws, "P::Choice::hub");
    assert_eq!(
        ws.named_after(chosen).len(),
        1,
        "the variant that refers to `hub` answers to its name"
    );
}
