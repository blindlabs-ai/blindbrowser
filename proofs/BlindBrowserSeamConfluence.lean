/-
  BlindBrowserSeamConfluence.lean
  Init-only Lean 4.36.0 weak-commutativity and confluence proofs for coupled browser seams:
    1. CanonicalUrl x ModuleGraph Seam (canonicalize/resolve quotient + uncanonicalized deadlock)
    2. EventLoop x AsyncAwait x MicrotaskDrain Seam (arrival-swap confluence + early-clear knockout)
    3. TreeScope x WebIdlMixin Seam (ParentNode mixin inheritance + empty DocumentFragment knockout)
    4. SilentSwallowHazard Classification (blank-page hazard invariant + fault-only gate knockout)
  Pure 7-bit ASCII, <= 100 cols, zero external imports, zero sorry, zero axiom, zero native_decide.
-/

namespace BlindBrowserSeamConfluence

-- ============================================================================
-- 1. CanonicalUrl x ModuleGraph Seam
-- ============================================================================

def cleanSeg (s : String) : Prop :=
  Not (s = "") /\ Not (s = ".") /\ Not (s = "..")

def validStack : List String -> Prop
  | [] => True
  | x :: xs => cleanSeg x /\ validStack xs

def normSeg (stk : List String) (seg : String) : List String :=
  if seg = "" then stk
  else if seg = "." then stk
  else if seg = ".." then
    match stk with
    | [] => []
    | _ :: rest => rest
  else seg :: stk

def canonPath (segs : List String) : List String :=
  (segs.foldl normSeg []).reverse

def resolveSpec (base spec : List String) : List String :=
  base ++ spec

def canonLookup (delivered requested : List String) : Bool :=
  canonPath delivered == canonPath requested

def rawLookup (delivered requested : List String) : Bool :=
  delivered == requested

theorem validStack_append {a b : List String} :
    validStack a -> validStack b -> validStack (a ++ b) := by
  intro ha hb
  induction a with
  | nil => exact hb
  | cons x xs ih =>
    simp [validStack] at ha
    exact And.intro ha.1 (ih ha.2)

theorem validStack_reverse {a : List String} :
    validStack a -> validStack a.reverse := by
  intro ha
  induction a with
  | nil => exact True.intro
  | cons x xs ih =>
    simp [validStack] at ha
    rw [List.reverse_cons]
    exact validStack_append (ih ha.2) (And.intro ha.1 True.intro)

theorem normSeg_preserves_valid (stk : List String) (seg : String) :
    validStack stk -> validStack (normSeg stk seg) := by
  intro h
  unfold normSeg
  split
  { exact h }
  { split
    { exact h }
    { split
      { cases stk with
        | nil => exact True.intro
        | cons _ rest => exact h.2 }
      { next hne1 hne2 hne3 =>
        exact And.intro (And.intro hne1 (And.intro hne2 hne3)) h } } }

theorem foldl_normSeg_valid (segs stk : List String) :
    validStack stk -> validStack (segs.foldl normSeg stk) := by
  intro h
  induction segs generalizing stk with
  | nil => exact h
  | cons s ss ih =>
    exact ih (normSeg stk s) (normSeg_preserves_valid stk s h)

theorem canonPath_valid (segs : List String) :
    validStack (canonPath segs) := by
  unfold canonPath
  exact validStack_reverse (foldl_normSeg_valid segs [] True.intro)

theorem normSeg_clean (stk : List String) (s : String) (hs : cleanSeg s) :
    normSeg stk s = s :: stk := by
  simp [normSeg, hs.1, hs.2.1, hs.2.2]

theorem foldl_normSeg_clean (xs stk : List String) (hx : validStack xs) :
    xs.foldl normSeg stk = xs.reverse ++ stk := by
  induction xs generalizing stk with
  | nil => simp
  | cons x xs ih =>
    simp [validStack] at hx
    simp [List.foldl_cons, normSeg_clean stk x hx.1, ih (x :: stk) hx.2]

theorem foldl_normSeg_append (xs ys stk : List String) :
    (xs ++ ys).foldl normSeg stk = ys.foldl normSeg (xs.foldl normSeg stk) := by
  induction xs generalizing stk with
  | nil => simp
  | cons x xs ih =>
    simp [List.cons_append, List.foldl_cons, ih (normSeg stk x)]

theorem canonPath_idempotent (segs : List String) :
    canonPath (canonPath segs) = canonPath segs := by
  have hv : validStack (canonPath segs) := canonPath_valid segs
  have hf := foldl_normSeg_clean (canonPath segs) [] hv
  unfold canonPath at hf
  unfold canonPath
  rw [hf, List.append_nil, List.reverse_reverse]

theorem resolve_canonicalize_commutes_quotient (base spec : List String) :
    canonPath (resolveSpec base spec) = canonPath (resolveSpec (canonPath base) spec) /\
    canonPath (canonPath (resolveSpec base spec)) = canonPath (resolveSpec base spec) := by
  refine And.intro ?_ (canonPath_idempotent (resolveSpec base spec))
  have hv : validStack (canonPath base) := canonPath_valid base
  have hf := foldl_normSeg_clean (canonPath base) [] hv
  have hrev : (canonPath base).reverse = base.foldl normSeg [] := by
    unfold canonPath
    rw [List.reverse_reverse]
  rw [hrev, List.append_nil] at hf
  unfold canonPath at hf
  unfold canonPath resolveSpec
  rw [foldl_normSeg_append, foldl_normSeg_append, hf]

theorem non_smuggling_parent_step_matches_canonical
    (p : List String) (x : String) (tail : List String) (hx : cleanSeg x) :
    canonPath (p ++ [x, ".."] ++ tail) = canonPath (p ++ tail) := by
  unfold canonPath
  rw [List.append_assoc, foldl_normSeg_append, foldl_normSeg_append]
  simp only [List.foldl_cons, List.foldl_nil]
  rw [normSeg_clean (p.foldl normSeg []) x hx]
  simp [normSeg]

theorem canonical_lookup_matches_delivered
    (p : List String) (x : String) (tail : List String) (hx : cleanSeg x) :
    canonLookup (p ++ tail) (p ++ [x, ".."] ++ tail) = true := by
  unfold canonLookup
  rw [non_smuggling_parent_step_matches_canonical p x tail hx]
  exact beq_self_eq_true (canonPath (p ++ tail))

-- Constructive negative knockout: uncanonicalized raw lookup deadlocks module readiness.
theorem uncanonicalized_lookup_deadlocks_readiness :
    let delivered := ["_app", "immutable", "chunks", "c.js"]
    let requested := ["_app", "immutable", "nodes", "..", "chunks", "c.js"]
    canonLookup delivered requested = true /\
    rawLookup delivered requested = false := by
  decide

-- ============================================================================
-- 2. EventLoop x AsyncAwait x MicrotaskDrain Seam
-- ============================================================================

structure AsyncEsmState where
  modAReady : Bool
  modBReady : Bool
  dynQueued : Bool
  dynDelivered : Bool
  microtasks : Nat
  evalA : Bool
  evalB : Bool
  evalDyn : Bool
  esmEpoch : Nat
  esmLastSeen : Nat
  deriving DecidableEq, Repr

inductive TaskEvent where
  | deliverA
  | deliverB
  | queueDyn
  | deliverDyn
  deriving DecidableEq, Repr

def applyTaskEvent (s : AsyncEsmState) : TaskEvent -> AsyncEsmState
  | TaskEvent.deliverA => { s with modAReady := true, esmEpoch := s.esmEpoch + 1 }
  | TaskEvent.deliverB => { s with modBReady := true, esmEpoch := s.esmEpoch + 1 }
  | TaskEvent.queueDyn =>
    { s with dynQueued := true, microtasks := s.microtasks + 1, esmEpoch := s.esmEpoch + 1 }
  | TaskEvent.deliverDyn => { s with dynDelivered := true, esmEpoch := s.esmEpoch + 1 }

def stageEsmDirty (s : AsyncEsmState) : Bool :=
  s.esmLastSeen != s.esmEpoch

def drainRound (s : AsyncEsmState) : AsyncEsmState :=
  if s.esmLastSeen == s.esmEpoch then
    s
  else
    let nextEvalA := s.evalA || s.modAReady
    let nextEvalB := s.evalB || s.modBReady
    let nextEvalDyn := s.evalDyn || (s.dynQueued && s.dynDelivered)
    let morePending := (s.microtasks > 0) || (s.dynQueued && !s.dynDelivered)
    let nextEpoch := if morePending then s.esmEpoch + 1 else s.esmEpoch
    { s with
      microtasks := 0
      evalA := nextEvalA
      evalB := nextEvalB
      evalDyn := nextEvalDyn
      esmEpoch := nextEpoch
      esmLastSeen := s.esmEpoch }

def drainAndSettle : Nat -> AsyncEsmState -> AsyncEsmState
  | 0, s => s
  | n + 1, s => drainAndSettle n (drainRound s)

structure SettledView where
  modAReady : Bool
  modBReady : Bool
  dynQueued : Bool
  dynDelivered : Bool
  microtasks : Nat
  evalA : Bool
  evalB : Bool
  evalDyn : Bool
  deriving DecidableEq, Repr

def settledView (s : AsyncEsmState) : SettledView :=
  { modAReady := s.modAReady
    modBReady := s.modBReady
    dynQueued := s.dynQueued
    dynDelivered := s.dynDelivered
    microtasks := s.microtasks
    evalA := s.evalA
    evalB := s.evalB
    evalDyn := s.evalDyn }

theorem applyTaskEvent_commutes (s : AsyncEsmState) (e1 e2 : TaskEvent) :
    applyTaskEvent (applyTaskEvent s e1) e2 =
    applyTaskEvent (applyTaskEvent s e2) e1 := by
  cases e1 <;> cases e2 <;> simp [applyTaskEvent, Nat.add_comm]

theorem direct_swap_confluent (s : AsyncEsmState) (e1 e2 : TaskEvent) (fuel : Nat) :
    settledView (drainAndSettle fuel (applyTaskEvent (applyTaskEvent s e1) e2)) =
    settledView (drainAndSettle fuel (applyTaskEvent (applyTaskEvent s e2) e1)) := by
  rw [applyTaskEvent_commutes s e1 e2]

def drainIdleBaseline (modAReady modBReady evalA evalB evalDyn : Bool) (ep : Nat) :
    AsyncEsmState :=
  { modAReady := modAReady
    modBReady := modBReady
    dynQueued := false
    dynDelivered := false
    microtasks := 0
    evalA := evalA
    evalB := evalB
    evalDyn := evalDyn
    esmEpoch := ep
    esmLastSeen := ep }

theorem interleaved_drain_confluent_under_swap
    (modAReady modBReady evalA evalB evalDyn : Bool) (ep : Nat) (e1 e2 : TaskEvent) :
    let s := drainIdleBaseline modAReady modBReady evalA evalB evalDyn ep
    settledView (drainAndSettle 3 (applyTaskEvent (drainRound (applyTaskEvent s e1)) e2)) =
    settledView (drainAndSettle 3 (applyTaskEvent (drainRound (applyTaskEvent s e2)) e1)) := by
  cases e1 <;> cases e2 <;>
    cases modAReady <;> cases modBReady <;> cases evalA <;> cases evalB <;> cases evalDyn <;>
    simp [drainIdleBaseline, applyTaskEvent, drainRound, drainAndSettle, settledView]

-- Constructive negative knockout: premature STAGE_ESM clearing drops pending dynamic imports.
def drainRoundPrematureClear (s : AsyncEsmState) : AsyncEsmState :=
  if s.esmLastSeen == s.esmEpoch then
    s
  else
    let spawnedDyn := s.microtasks > 0
    let nextDynQueued := s.dynQueued || spawnedDyn
    let nextEvalDyn := s.evalDyn || (s.dynQueued && s.dynDelivered)
    { s with
      dynQueued := nextDynQueued
      microtasks := 0
      evalA := s.evalA || s.modAReady
      evalB := s.evalB || s.modBReady
      evalDyn := nextEvalDyn
      esmLastSeen := s.esmEpoch }

def drainRoundGuardedDyn (s : AsyncEsmState) : AsyncEsmState :=
  if s.esmLastSeen == s.esmEpoch then
    s
  else
    let spawnedDyn := s.microtasks > 0
    let nextDynQueued := s.dynQueued || spawnedDyn
    let nextEvalDyn := s.evalDyn || (s.dynQueued && s.dynDelivered)
    let morePending := spawnedDyn || (nextDynQueued && !s.dynDelivered)
    let nextEpoch := if morePending then s.esmEpoch + 1 else s.esmEpoch
    { s with
      dynQueued := nextDynQueued
      microtasks := 0
      evalA := s.evalA || s.modAReady
      evalB := s.evalB || s.modBReady
      evalDyn := nextEvalDyn
      esmEpoch := nextEpoch
      esmLastSeen := s.esmEpoch }

theorem premature_stage_esm_clear_drops_dyn_import :
    let init : AsyncEsmState :=
      { modAReady := true, modBReady := false, dynQueued := false, dynDelivered := true,
        microtasks := 1, evalA := false, evalB := false, evalDyn := false,
        esmEpoch := 1, esmLastSeen := 0 }
    let afterPremature := drainRoundPrematureClear (drainRoundPrematureClear init)
    let afterGuarded := drainRoundGuardedDyn (drainRoundGuardedDyn init)
    stageEsmDirty (drainRoundPrematureClear init) = false /\
    afterPremature.evalDyn = false /\
    afterGuarded.evalDyn = true := by
  decide

-- ============================================================================
-- 3. TreeScope x WebIdlMixin Seam
-- ============================================================================

inductive TreeScopeKind where
  | document
  | documentFragment
  | shadowRoot
  deriving DecidableEq, Repr

inductive ParentNodeMethod where
  | querySelector
  | querySelectorAll
  | getElementById
  | prepend
  | append
  | replaceChildren
  deriving DecidableEq, Repr

inductive WebIdlImpl where
  | missing
  | nativeMixin (m : ParentNodeMethod)
  | wrapped (tag : Nat) (inner : WebIdlImpl)
  deriving DecidableEq, Repr

def parentInterface : TreeScopeKind -> Option TreeScopeKind
  | TreeScopeKind.shadowRoot => some TreeScopeKind.documentFragment
  | TreeScopeKind.documentFragment => none
  | TreeScopeKind.document => none

def lookupProto (tbl : TreeScopeKind -> ParentNodeMethod -> WebIdlImpl)
    (k : TreeScopeKind) (m : ParentNodeMethod) : WebIdlImpl :=
  match tbl k m with
  | WebIdlImpl.missing =>
    match parentInterface k with
    | some p => tbl p m
    | none => WebIdlImpl.missing
  | impl => impl

def unifiedParentNodeTable (k : TreeScopeKind) (m : ParentNodeMethod) : WebIdlImpl :=
  match k with
  | TreeScopeKind.document => WebIdlImpl.nativeMixin m
  | TreeScopeKind.documentFragment => WebIdlImpl.nativeMixin m
  | TreeScopeKind.shadowRoot =>
    match m with
    | ParentNodeMethod.querySelector => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.querySelectorAll => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.getElementById => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.prepend => WebIdlImpl.missing
    | ParentNodeMethod.append => WebIdlImpl.missing
    | ParentNodeMethod.replaceChildren => WebIdlImpl.missing

def wrapProtoMethod (tbl : TreeScopeKind -> ParentNodeMethod -> WebIdlImpl)
    (target : TreeScopeKind) (mTarget : ParentNodeMethod) (tag : Nat)
    (k : TreeScopeKind) (m : ParentNodeMethod) : WebIdlImpl :=
  if k == target && m == mTarget then
    match tbl k m with
    | WebIdlImpl.missing => WebIdlImpl.missing
    | impl => WebIdlImpl.wrapped tag impl
  else
    tbl k m

theorem parentNode_mixin_total_across_treescope
    (k : TreeScopeKind) (m : ParentNodeMethod) :
    lookupProto unifiedParentNodeTable k m = WebIdlImpl.nativeMixin m := by
  cases k <;> cases m <;> rfl

theorem proto_wrap_commutes_with_shadow_lookup (tag : Nat) (m : ParentNodeMethod)
    (hinh : m = ParentNodeMethod.prepend \/ m = ParentNodeMethod.append \/
            m = ParentNodeMethod.replaceChildren) :
    lookupProto
      (wrapProtoMethod unifiedParentNodeTable TreeScopeKind.documentFragment m tag)
      TreeScopeKind.shadowRoot m =
    WebIdlImpl.wrapped tag
      (lookupProto unifiedParentNodeTable TreeScopeKind.documentFragment m) := by
  rcases hinh with rfl | rfl | rfl <;> rfl

-- Constructive negative knockout: empty DocumentFragment traps ShadowRoot mixin patching.
def legacyEmptyDocFragTable (k : TreeScopeKind) (m : ParentNodeMethod) : WebIdlImpl :=
  match k with
  | TreeScopeKind.document => WebIdlImpl.nativeMixin m
  | TreeScopeKind.documentFragment => WebIdlImpl.missing
  | TreeScopeKind.shadowRoot =>
    match m with
    | ParentNodeMethod.querySelector => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.querySelectorAll => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.getElementById => WebIdlImpl.nativeMixin m
    | ParentNodeMethod.prepend => WebIdlImpl.missing
    | ParentNodeMethod.append => WebIdlImpl.missing
    | ParentNodeMethod.replaceChildren => WebIdlImpl.missing

theorem empty_doc_frag_traps_shadow_root_patch (tag : Nat) :
    lookupProto legacyEmptyDocFragTable TreeScopeKind.shadowRoot ParentNodeMethod.append =
      WebIdlImpl.missing /\
    lookupProto
      (wrapProtoMethod legacyEmptyDocFragTable
        TreeScopeKind.documentFragment ParentNodeMethod.append tag)
      TreeScopeKind.shadowRoot ParentNodeMethod.append =
      WebIdlImpl.missing /\
    lookupProto
      (wrapProtoMethod unifiedParentNodeTable
        TreeScopeKind.documentFragment ParentNodeMethod.append tag)
      TreeScopeKind.shadowRoot ParentNodeMethod.append =
      WebIdlImpl.wrapped tag (WebIdlImpl.nativeMixin ParentNodeMethod.append) := by
  refine And.intro rfl (And.intro rfl rfl)

-- ============================================================================
-- 4. SilentSwallowHazard Classification Invariant
-- ============================================================================

inductive PaintCmdKind where
  | fillRect
  | strokeRect
  | textRun
  | drawImage
  deriving DecidableEq, Repr

def countTextRuns : List PaintCmdKind -> Nat
  | [] => 0
  | PaintCmdKind.textRun :: rest => countTextRuns rest + 1
  | _ :: rest => countTextRuns rest

structure RenderTelemetry where
  loadFaults : Nat
  paintCmds : Nat
  textRuns : Nat
  scriptsExecuted : Nat
  deriving DecidableEq, Repr

inductive PageHealth where
  | clean
  | faulted
  | silentSwallowHazard
  deriving DecidableEq, Repr

def classifyPageHealth (t : RenderTelemetry) : PageHealth :=
  if t.loadFaults > 0 then PageHealth.faulted
  else if t.scriptsExecuted > 0 && t.paintCmds <= 4 && t.textRuns == 0 then
    PageHealth.silentSwallowHazard
  else
    PageHealth.clean

def faultOnlyClassify (t : RenderTelemetry) : PageHealth :=
  if t.loadFaults > 0 then PageHealth.faulted else PageHealth.clean

theorem silent_swallow_hazard_classified (t : RenderTelemetry)
    (hf : t.loadFaults = 0)
    (hp : t.paintCmds <= 4)
    (ht : t.textRuns = 0)
    (hs : 0 < t.scriptsExecuted) :
    classifyPageHealth t = PageHealth.silentSwallowHazard /\
    Not (classifyPageHealth t = PageHealth.clean) := by
  unfold classifyPageHealth
  have hfn : Not (t.loadFaults > 0) := by omega
  have hcond : (t.scriptsExecuted > 0 && t.paintCmds <= 4 && t.textRuns == 0) = true := by
    simp [hs, hp, ht]
  simp [hfn, hcond]

theorem hydrated_page_clears_hazard (t : RenderTelemetry)
    (hf : t.loadFaults = 0)
    (hhyd : 4 < t.paintCmds \/ 0 < t.textRuns) :
    classifyPageHealth t = PageHealth.clean := by
  unfold classifyPageHealth
  have hfn : Not (t.loadFaults > 0) := by omega
  have hcond : (t.scriptsExecuted > 0 && t.paintCmds <= 4 && t.textRuns == 0) = false := by
    rcases hhyd with hp | ht
    { have h1 : decide (t.paintCmds <= 4) = false := decide_eq_false (by omega)
      simp [h1] }
    { have h2 : (t.textRuns == 0) = false := beq_false_of_ne (by omega)
      simp [h2] }
  simp [hfn, hcond]

theorem countTextRuns_swap (a b : PaintCmdKind) (xs : List PaintCmdKind) :
    countTextRuns (a :: b :: xs) = countTextRuns (b :: a :: xs) := by
  cases a <;> cases b <;> simp [countTextRuns, Nat.add_comm]

theorem paint_swap_preserves_health (loadFaults scripts : Nat)
    (a b : PaintCmdKind) (xs : List PaintCmdKind) :
    let t1 : RenderTelemetry :=
      { loadFaults := loadFaults, paintCmds := (a :: b :: xs).length,
        textRuns := countTextRuns (a :: b :: xs), scriptsExecuted := scripts }
    let t2 : RenderTelemetry :=
      { loadFaults := loadFaults, paintCmds := (b :: a :: xs).length,
        textRuns := countTextRuns (b :: a :: xs), scriptsExecuted := scripts }
    classifyPageHealth t1 = classifyPageHealth t2 := by
  simp [List.length_cons, countTextRuns_swap]

-- Constructive negative knockout: fault-only gating misses blank crashes.
theorem fault_only_gate_misses_blank_crash :
    let blankCrash : RenderTelemetry :=
      { loadFaults := 0, paintCmds := 1, textRuns := 0, scriptsExecuted := 1 }
    faultOnlyClassify blankCrash = PageHealth.clean /\
    classifyPageHealth blankCrash = PageHealth.silentSwallowHazard /\
    Not (PageHealth.clean = PageHealth.silentSwallowHazard) := by
  refine And.intro rfl (And.intro rfl ?_)
  intro h
  cases h

end BlindBrowserSeamConfluence
