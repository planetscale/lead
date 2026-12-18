// Copyright (C) 2026 PlanetScale
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.
//
// The full license text is available in LICENSE.
use pgrx::{PgMemoryContexts, pg_sys};
use std::borrow::Borrow;
use std::cell::RefCell;

/// What a call site keeps: the key of its last call and what was built from it.
type Slot<K, V> = RefCell<Option<(K, V)>>;

/// Runs `then` on the value for `key`, reusing the value the call site made
/// for its previous call when that call's key is equal. A scan calls the
/// function once per row, usually with the same key, and building the value
/// (parsing a query, compiling a pipeline) costs far more than comparing
/// keys. The call site keeps one entry, so a key that changes from row to
/// row is rebuilt for each row. `build` returns the owned key to keep with
/// its value; a failed `build` keeps nothing.
///
/// The entry lives in `fcinfo`'s `flinfo->fn_extra`, in the memory context
/// of the call site, and is dropped with it. A call without a `flinfo`
/// builds the value for this call only.
///
/// # Safety
/// `fcinfo` is null or the live call of a function that uses `fn_extra` for
/// nothing but a `call_site` entry of these types `K` and `V`.
pub(crate) unsafe fn call_site<Q, K, V, R, E>(
    fcinfo: pg_sys::FunctionCallInfo,
    key: &Q,
    build: impl FnOnce(&Q) -> Result<(K, V), E>,
    then: impl FnOnce(&V) -> R,
) -> Result<R, E>
where
    Q: PartialEq + ?Sized,
    K: Borrow<Q>,
{
    // SAFETY: the caller's live call, so `flinfo` is null or valid.
    let Some(slot) = (unsafe { slot::<K, V>(fcinfo) }) else {
        return build(key).map(|(_, value)| then(&value));
    };
    let hit = slot
        .borrow()
        .as_ref()
        .is_some_and(|(kept, _)| kept.borrow() == key);
    if !hit {
        *slot.borrow_mut() = Some(build(key)?);
    }
    let kept = slot.borrow();
    let (_, value) = kept
        .as_ref()
        .expect("the slot holds the entry just checked or built");
    Ok(then(value))
}

/// The call site's slot, made on first use, or `None` when `fcinfo` has no
/// `flinfo` to keep it in.
///
/// # Safety
/// As for [`call_site`].
unsafe fn slot<'a, K, V>(fcinfo: pg_sys::FunctionCallInfo) -> Option<&'a Slot<K, V>> {
    // SAFETY: `fcinfo` and its `flinfo` are valid for the call. `fn_extra`
    // is null or the `Slot` made below, which sits in `fn_mcxt` and so
    // outlives the call that borrows it.
    unsafe {
        if fcinfo.is_null() {
            return None;
        }
        let function = (*fcinfo).flinfo;
        if function.is_null() || (*function).fn_mcxt.is_null() {
            return None;
        }
        if (*function).fn_extra.is_null() {
            let made =
                PgMemoryContexts::For((*function).fn_mcxt)
                    .leak_and_drop_on_delete(Slot::<K, V>::new(None));
            (*function).fn_extra = made.cast();
        }
        Some(&*(*function).fn_extra.cast::<Slot<K, V>>())
    }
}
