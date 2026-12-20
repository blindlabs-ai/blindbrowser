/-
  BlindBrowserSeamConfluence.lean
  Init-only Lean 4.36.0 weak-commutativity and confluence proofs for coupled browser seams:
    1. CanonicalUrl x ModuleGraph Seam (canonicalize/resolve quotient + uncanonicalized deadlock)
    2. EventLoop x AsyncAwait x MicrotaskDrain Seam (arrival-swap confluence + early-clear knockout)
    3. TreeScope x WebIdlMixin Seam (ParentNode mixin inheritance + empty DocumentFragment knockout)
    4. SilentSwallowHazard Classification (blank-page hazard invariant + fault-only gate knockout)
    5. Post-Canonical CanonicalHttpUrl Specificity (RFC 3986 resolve + pre-canonical knockout)
    6. Hydration Entropy Collapse Law (SSR erasure classification + fault-only gate knockout)
    7. Bounded Detached CallFrame Stack Law (O(1) native stack + native recursion knockout)
    8. Stratified 4-Phase HTML Event-Loop Law (Turn -> Microtask -> Timer -> Render + knockout)
    9. Single-Arena Functorial Equivalence Law (DomArena live/detached identity + knockout)
   10. Primordial-Only Prototype Pollution Guard & Non-Autoimmune Tolerance + knockouts
   11. Small-Step Re-Entrant Guest+Host Bisimulation, Minimal Host-Trace Record/Replay,
       Uncatchable Trap Non-Fallthrough & Disjoint DOM Confluence + knockouts
   12. Declarative WebIDL DAG Acyclicity, [Reflect] Content-Attribute Lens Laws,
       Disjoint Attribute/Element Commutativity & Primordial Isolation + knockouts
   13. WHATWG Entity Prefix-Trie Longest-Match Determinism, WebIDL Non-Node Receiver
       Brand Safety & Arity/Coercion Primordial Preservation + knockouts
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

-- ============================================================================
-- 5. Post-Canonical CanonicalHttpUrl Specificity Law
-- ============================================================================

inductive HttpScheme where
  | http
  | https
  | other
  deriving DecidableEq, Repr

def isAllowedScheme : HttpScheme -> Bool
  | HttpScheme.http => true
  | HttpScheme.https => true
  | HttpScheme.other => false

def isBlockedSsrfHost (host : String) : Bool :=
  host == "" ||
  host == "127.0.0.1" ||
  host == "169.254.169.254" ||
  host == "[::1]" ||
  host == "localhost"

def hasRawDotDot : List String -> Bool
  | [] => false
  | s :: rest => (s == "..") || hasRawDotDot rest

structure RawEgressReq where
  scheme : HttpScheme
  host : String
  relSegs : List String
  hasSmugglingTok : Bool
  deriving DecidableEq, Repr

structure CanonicalHttpUrl where
  scheme : HttpScheme
  host : String
  canonSegs : List String
  deriving DecidableEq, Repr

def preCanonicalEgress (allowedHost : String) (baseSegs : List String)
    (req : RawEgressReq) : Option CanonicalHttpUrl :=
  if req.hasSmugglingTok then none
  else if hasRawDotDot req.relSegs then none
  else if !isAllowedScheme req.scheme then none
  else if isBlockedSsrfHost req.host then none
  else if req.host != allowedHost then none
  else
    let resolved := canonPath (resolveSpec baseSegs req.relSegs)
    if resolved.length > 64 then none
    else some { scheme := req.scheme, host := req.host, canonSegs := resolved }

def canonicalEgress (allowedHost : String) (baseSegs : List String)
    (req : RawEgressReq) : Option CanonicalHttpUrl :=
  if req.hasSmugglingTok then none
  else if !isAllowedScheme req.scheme then none
  else if isBlockedSsrfHost req.host then none
  else if req.host != allowedHost then none
  else
    let resolved := canonPath (resolveSpec baseSegs req.relSegs)
    if resolved.length > 64 then none
    else some { scheme := req.scheme, host := req.host, canonSegs := resolved }

theorem canonical_relative_parent_egress_succeeds
    (allowedHost dir : String) (p tail : List String) (req : RawEgressReq)
    (hsch : isAllowedScheme req.scheme = true)
    (hssrf : isBlockedSsrfHost req.host = false)
    (hhost : req.host = allowedHost)
    (hsmug : req.hasSmugglingTok = false)
    (hdir : cleanSeg dir)
    (hp : validStack p)
    (htail : validStack tail)
    (hrel : req.relSegs = [".."] ++ tail)
    (hlen : (p ++ tail).length <= 64) :
    canonicalEgress allowedHost (p ++ [dir]) req =
      some { scheme := req.scheme, host := req.host, canonSegs := p ++ tail } := by
  have hvalid : validStack (p ++ tail) := validStack_append hp htail
  have hfold : (p ++ tail).foldl normSeg [] = (p ++ tail).reverse := by
    have hf := foldl_normSeg_clean (p ++ tail) [] hvalid
    rw [List.append_nil] at hf
    exact hf
  have hcanon : canonPath (resolveSpec (p ++ [dir]) req.relSegs) = p ++ tail := by
    rw [hrel]
    unfold resolveSpec
    have hassoc : (p ++ [dir]) ++ ([".."] ++ tail) = p ++ [dir, ".."] ++ tail := by
      simp [List.append_assoc]
    rw [hassoc, non_smuggling_parent_step_matches_canonical p dir tail hdir]
    unfold canonPath
    rw [hfold, List.reverse_reverse]
  have hlen2 : p.length + tail.length <= 64 := by
    rw [<- List.length_append]
    exact hlen
  have hneq : (req.host != allowedHost) = false := by
    simp [hhost]
  unfold canonicalEgress
  simp [hsmug, hsch, hssrf, hneq, hcanon]
  omega

theorem canonical_egress_blocks_raw_smuggling
    (allowedHost : String) (baseSegs : List String) (req : RawEgressReq)
    (hsmug : req.hasSmugglingTok = true) :
    canonicalEgress allowedHost baseSegs req = none := by
  unfold canonicalEgress
  simp [hsmug]

theorem canonical_egress_blocks_post_canonical_ssrf
    (allowedHost : String) (baseSegs : List String) (req : RawEgressReq)
    (hbad : isBlockedSsrfHost req.host = true \/ isAllowedScheme req.scheme = false) :
    canonicalEgress allowedHost baseSegs req = none := by
  unfold canonicalEgress
  rcases hbad with hssrf | hsch
  { by_cases hsm : req.hasSmugglingTok = true
    { simp [hsm] }
    { by_cases ha : isAllowedScheme req.scheme = true
      { simp [hsm, ha, hssrf] }
      { simp [hsm, ha] } } }
  { by_cases hsm : req.hasSmugglingTok = true
    { simp [hsm] }
    { simp [hsm, hsch] } }

theorem canonical_egress_enforces_depth_bound
    (allowedHost : String) (baseSegs : List String) (req : RawEgressReq)
    (hdeep : (canonPath (resolveSpec baseSegs req.relSegs)).length > 64) :
    canonicalEgress allowedHost baseSegs req = none := by
  unfold canonicalEgress
  by_cases hsm : req.hasSmugglingTok = true
  { simp [hsm] }
  { by_cases ha : isAllowedScheme req.scheme = true
    { by_cases hs : isBlockedSsrfHost req.host = true
      { simp [hsm, ha, hs] }
      { by_cases hh : (req.host != allowedHost) = true
        { simp [hsm, ha, hs, hh] }
        { simp [hsm, ha, hs, hh, hdeep] } } }
    { simp [hsm, ha] } }

theorem canonical_egress_preserves_valid_stack
    (allowedHost : String) (baseSegs : List String) (req : RawEgressReq)
    (cu : CanonicalHttpUrl)
    (hok : canonicalEgress allowedHost baseSegs req = some cu) :
    validStack cu.canonSegs := by
  unfold canonicalEgress at hok
  split at hok
  { cases hok }
  { split at hok
    { cases hok }
    { split at hok
      { cases hok }
      { split at hok
        { cases hok }
        { dsimp at hok
          split at hok
          { cases hok }
          { injection hok with hcu
            rw [<- hcu]
            exact canonPath_valid (resolveSpec baseSegs req.relSegs) } } } } }

-- Constructive negative knockout: pre-canonical ".." rejection blocks valid doc sub-pages,
-- whereas post-canonical egress admits "../_static/x.js" and still blocks "%2e%2e" and SSRF.
theorem pre_canonical_dotdot_blocks_valid_doc_subpage :
    let baseSegs := ["3", "library"]
    let docReq : RawEgressReq :=
      { scheme := HttpScheme.https, host := "docs.python.org",
        relSegs := ["..", "_static", "x.js"], hasSmugglingTok := false }
    let smugReq : RawEgressReq :=
      { scheme := HttpScheme.https, host := "docs.python.org",
        relSegs := ["..", "_static", "x.js"], hasSmugglingTok := true }
    let ssrf127 : RawEgressReq :=
      { scheme := HttpScheme.http, host := "127.0.0.1",
        relSegs := ["..", "_static", "x.js"], hasSmugglingTok := false }
    let ssrfMeta : RawEgressReq :=
      { scheme := HttpScheme.http, host := "169.254.169.254",
        relSegs := ["latest", "meta-data"], hasSmugglingTok := false }
    preCanonicalEgress "docs.python.org" baseSegs docReq = none /\
    canonicalEgress "docs.python.org" baseSegs docReq =
      some { scheme := HttpScheme.https, host := "docs.python.org",
             canonSegs := ["3", "_static", "x.js"] } /\
    canonicalEgress "docs.python.org" baseSegs smugReq = none /\
    canonicalEgress "127.0.0.1" baseSegs ssrf127 = none /\
    canonicalEgress "169.254.169.254" baseSegs ssrfMeta = none := by
  refine And.intro rfl (And.intro rfl (And.intro rfl (And.intro rfl rfl)))

-- ============================================================================
-- 6. Hydration Entropy Collapse Law
-- ============================================================================

structure HydrationTelemetry where
  loadFaults : Nat
  paint0 : Nat
  text0 : Nat
  paintF : Nat
  textF : Nat
  deriving DecidableEq, Repr

inductive HydrationHealth where
  | healthy
  | faulted
  | hydrationCollapse
  deriving DecidableEq, Repr

def classifyHydration (h : HydrationTelemetry) : HydrationHealth :=
  if h.loadFaults > 0 then HydrationHealth.faulted
  else if h.text0 >= 50 && 4 * h.textF < h.text0 then HydrationHealth.hydrationCollapse
  else HydrationHealth.healthy

def faultOnlyHydration (h : HydrationTelemetry) : HydrationHealth :=
  if h.loadFaults > 0 then HydrationHealth.faulted else HydrationHealth.healthy

theorem hydration_collapse_classified (h : HydrationTelemetry)
    (hf : h.loadFaults = 0)
    (ht0 : 50 <= h.text0)
    (hcol : 4 * h.textF < h.text0) :
    classifyHydration h = HydrationHealth.hydrationCollapse /\
    Not (classifyHydration h = HydrationHealth.healthy) := by
  unfold classifyHydration
  have hfn : Not (h.loadFaults > 0) := by omega
  have hc1 : decide (h.text0 >= 50) = true := decide_eq_true ht0
  have hc2 : decide (4 * h.textF < h.text0) = true := decide_eq_true hcol
  simp [hfn, hc1, hc2]

theorem hydration_preservation_clears_collapse (h : HydrationTelemetry)
    (hf : h.loadFaults = 0)
    (hok : h.text0 < 50 \/ h.text0 <= 4 * h.textF) :
    classifyHydration h = HydrationHealth.healthy := by
  unfold classifyHydration
  have hfn : Not (h.loadFaults > 0) := by omega
  have hcond : (decide (h.text0 >= 50) && decide (4 * h.textF < h.text0)) = false := by
    rcases hok with hlt | hkeep
    { have h1 : decide (h.text0 >= 50) = false := decide_eq_false (by omega)
      simp [h1] }
    { have h2 : decide (4 * h.textF < h.text0) = false := decide_eq_false (by omega)
      simp [h2] }
  simp [hfn, hcond]

theorem hydration_collapse_monotone_in_erasure (h1 h2 : HydrationTelemetry)
    (hc1 : classifyHydration h1 = HydrationHealth.hydrationCollapse)
    (hf2 : h2.loadFaults = 0)
    (ht0 : h1.text0 <= h2.text0)
    (htf : h2.textF <= h1.textF) :
    classifyHydration h2 = HydrationHealth.hydrationCollapse := by
  unfold classifyHydration at hc1
  split at hc1
  { cases hc1 }
  { split at hc1
    { next hcond =>
      have hpair := Bool.and_eq_true_iff.mp hcond
      have hs1 : 50 <= h1.text0 := of_decide_eq_true hpair.1
      have hk1 : 4 * h1.textF < h1.text0 := of_decide_eq_true hpair.2
      exact (hydration_collapse_classified h2 hf2 (by omega) (by omega)).1 }
    { cases hc1 } }

theorem hydration_collapse_fault_priority (h : HydrationTelemetry)
    (hf : 0 < h.loadFaults) :
    classifyHydration h = HydrationHealth.faulted := by
  unfold classifyHydration
  simp [hf]

-- Constructive negative knockout: fault-only gating misses ErrorBoundary erasure (888 -> 30).
theorem fault_only_gate_misses_error_boundary_erasure :
    let ghRepoErasure : HydrationTelemetry :=
      { loadFaults := 0, paint0 := 1837, text0 := 888, paintF := 194, textF := 30 }
    faultOnlyHydration ghRepoErasure = HydrationHealth.healthy /\
    classifyHydration ghRepoErasure = HydrationHealth.hydrationCollapse /\
    Not (HydrationHealth.healthy = HydrationHealth.hydrationCollapse) := by
  refine And.intro rfl (And.intro rfl ?_)
  intro h
  cases h

-- ============================================================================
-- 7. Bounded Detached CallFrame Stack Law
-- ============================================================================

inductive VmStep where
  | pushCall (frameId : Nat)
  | popReturn
  | stay
  deriving DecidableEq, Repr

structure DetachedVmState where
  heapFrames : List Nat
  nativeStackHeight : Nat
  maxDepth : Nat
  trapped : Bool
  deriving DecidableEq, Repr

def initDetached (maxD : Nat) : DetachedVmState :=
  { heapFrames := [], nativeStackHeight := 1, maxDepth := maxD, trapped := false }

def stepDetached (s : DetachedVmState) : VmStep -> DetachedVmState
  | VmStep.pushCall fid =>
    if s.trapped then s
    else if s.heapFrames.length + 1 > s.maxDepth then { s with trapped := true }
    else { s with heapFrames := fid :: s.heapFrames }
  | VmStep.popReturn =>
    if s.trapped then s
    else
      match s.heapFrames with
      | [] => s
      | _ :: rest => { s with heapFrames := rest }
  | VmStep.stay => s

def runDetached : List VmStep -> DetachedVmState -> DetachedVmState
  | [], s => s
  | op :: ops, s => runDetached ops (stepDetached s op)

def pushChain : Nat -> List VmStep
  | 0 => []
  | n + 1 => VmStep.pushCall n :: pushChain n

def popChain : Nat -> List VmStep
  | 0 => []
  | n + 1 => VmStep.popReturn :: popChain n

structure NativeRecVmState where
  nativeStackHeight : Nat
  maxNativeFrames : Nat
  overflowed : Bool
  deriving DecidableEq, Repr

def stepNativeRec (s : NativeRecVmState) : VmStep -> NativeRecVmState
  | VmStep.pushCall _ =>
    let nextH := s.nativeStackHeight + 1
    { s with
      nativeStackHeight := nextH
      overflowed := s.overflowed || (nextH > s.maxNativeFrames) }
  | VmStep.popReturn =>
    { s with nativeStackHeight := s.nativeStackHeight - 1 }
  | VmStep.stay => s

def runNativeRec : List VmStep -> NativeRecVmState -> NativeRecVmState
  | [], s => s
  | op :: ops, s => runNativeRec ops (stepNativeRec s op)

theorem detached_step_preserves_native_stack (s : DetachedVmState) (op : VmStep) :
    (stepDetached s op).nativeStackHeight = s.nativeStackHeight := by
  cases op with
  | pushCall _ =>
    dsimp [stepDetached]
    split
    { rfl }
    { split <;> rfl }
  | popReturn =>
    dsimp [stepDetached]
    split
    { rfl }
    { cases s.heapFrames <;> rfl }
  | stay => rfl

theorem detached_run_preserves_o1_native_stack (ops : List VmStep) (s : DetachedVmState) :
    (runDetached ops s).nativeStackHeight = s.nativeStackHeight := by
  induction ops generalizing s with
  | nil => rfl
  | cons op rest ih =>
    dsimp [runDetached]
    rw [ih (stepDetached s op), detached_step_preserves_native_stack s op]

theorem runDetached_append (xs ys : List VmStep) (s : DetachedVmState) :
    runDetached (xs ++ ys) s = runDetached ys (runDetached xs s) := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
    simp [List.cons_append, runDetached, ih (stepDetached s x)]

theorem detached_pushChain_ok (n : Nat) (s : DetachedVmState)
    (ht : s.trapped = false)
    (hfit : s.heapFrames.length + n <= s.maxDepth) :
    (runDetached (pushChain n) s).trapped = false /\
    (runDetached (pushChain n) s).heapFrames.length = s.heapFrames.length + n /\
    (runDetached (pushChain n) s).nativeStackHeight = s.nativeStackHeight := by
  induction n generalizing s with
  | zero =>
    simp [pushChain, runDetached, ht]
  | succ k ih =>
    unfold pushChain runDetached
    have hstep : stepDetached s (VmStep.pushCall k) =
        { s with heapFrames := k :: s.heapFrames } := by
      unfold stepDetached
      have hno : Not (s.heapFrames.length + 1 > s.maxDepth) := by omega
      simp [ht, hno]
    rw [hstep]
    have hih := ih { s with heapFrames := k :: s.heapFrames } ht (by
      simp [List.length_cons]
      omega)
    refine And.intro hih.1 (And.intro ?_ hih.2.2)
    have hlen := hih.2.1
    simp [List.length_cons] at hlen
    omega

theorem detached_bounded_depth_never_traps (n maxD : Nat) (hfit : n <= maxD) :
    let res := runDetached (pushChain n) (initDetached maxD)
    res.trapped = false /\ res.heapFrames.length = n /\ res.nativeStackHeight = 1 := by
  have h := detached_pushChain_ok n (initDetached maxD) rfl (by
    simp [initDetached, hfit])
  simpa [initDetached] using h

theorem detached_pushChain_traps_if_trapped (n : Nat) (s : DetachedVmState)
    (ht : s.trapped = true) :
    runDetached (pushChain n) s = s := by
  induction n generalizing s with
  | zero => rfl
  | succ k ih =>
    unfold pushChain runDetached
    have hstep : stepDetached s (VmStep.pushCall k) = s := by
      unfold stepDetached
      simp [ht]
    rw [hstep]
    exact ih s ht

theorem detached_overflow_traps_cleanly (n maxD : Nat) (hover : maxD < n) :
    let res := runDetached (pushChain n) (initDetached maxD)
    res.trapped = true /\ res.heapFrames.length <= maxD /\ res.nativeStackHeight = 1 := by
  have hnstk : (runDetached (pushChain n) (initDetached maxD)).nativeStackHeight = 1 :=
    detached_run_preserves_o1_native_stack (pushChain n) (initDetached maxD)
  suffices hsuff : forall k (s : DetachedVmState),
      s.heapFrames.length <= s.maxDepth ->
      s.maxDepth < s.heapFrames.length + k ->
      (runDetached (pushChain k) s).trapped = true /\
      (runDetached (pushChain k) s).heapFrames.length <= s.maxDepth by
    have hcore := hsuff n (initDetached maxD)
      (by simp [initDetached]) (by simp [initDetached, hover])
    exact And.intro hcore.1 (And.intro hcore.2 hnstk)
  intro k
  induction k with
  | zero =>
    intro s hle hlt
    omega
  | succ m ih =>
    intro s hle hlt
    unfold pushChain runDetached
    by_cases htr : s.trapped = true
    { have hst : stepDetached s (VmStep.pushCall m) = s := by
        unfold stepDetached
        simp [htr]
      rw [hst, detached_pushChain_traps_if_trapped m s htr]
      exact And.intro htr hle }
    { have htrf : s.trapped = false := Bool.eq_false_iff.mpr htr
      by_cases hfull : s.heapFrames.length + 1 > s.maxDepth
      { have hst : stepDetached s (VmStep.pushCall m) = { s with trapped := true } := by
          unfold stepDetached
          simp [htrf, hfull]
        rw [hst, detached_pushChain_traps_if_trapped m { s with trapped := true } rfl]
        exact And.intro rfl hle }
      { have hst : stepDetached s (VmStep.pushCall m) =
            { s with heapFrames := m :: s.heapFrames } := by
          unfold stepDetached
          simp [htrf, hfull]
        rw [hst]
        exact ih { s with heapFrames := m :: s.heapFrames }
          (by simp [List.length_cons]; omega)
          (by simp [List.length_cons]; omega) } }

theorem detached_popChain_unwinds (n : Nat) (s : DetachedVmState)
    (ht : s.trapped = false)
    (hlen : n <= s.heapFrames.length) :
    (runDetached (popChain n) s).trapped = false /\
    (runDetached (popChain n) s).heapFrames.length = s.heapFrames.length - n /\
    (runDetached (popChain n) s).nativeStackHeight = s.nativeStackHeight := by
  induction n generalizing s with
  | zero =>
    simp [popChain, runDetached, ht]
  | succ k ih =>
    cases hfs : s.heapFrames with
    | nil =>
      rw [hfs] at hlen
      simp at hlen
    | cons hd tl =>
      unfold popChain runDetached
      have hstep : stepDetached s VmStep.popReturn = { s with heapFrames := tl } := by
        unfold stepDetached
        simp [ht, hfs]
      rw [hstep]
      have hlen2 : k <= tl.length := by
        rw [hfs] at hlen
        simp [List.length_cons] at hlen
        omega
      have hih := ih { s with heapFrames := tl } ht hlen2
      refine And.intro hih.1 (And.intro ?_ hih.2.2)
      have hl := hih.2.1
      simp at hl
      simp [List.length_cons]
      omega

theorem detached_call_return_roundtrip (n maxD : Nat) (hfit : n <= maxD) :
    let res := runDetached (pushChain n ++ popChain n) (initDetached maxD)
    res.trapped = false /\ res.heapFrames = [] /\ res.nativeStackHeight = 1 := by
  rw [runDetached_append]
  have hpush := detached_pushChain_ok n (initDetached maxD) rfl (by simp [initDetached, hfit])
  have hpop := detached_popChain_unwinds n (runDetached (pushChain n) (initDetached maxD))
    hpush.1 (by rw [hpush.2.1]; simp [initDetached])
  have hzero : (runDetached (popChain n)
      (runDetached (pushChain n) (initDetached maxD))).heapFrames.length = 0 := by
    rw [hpop.2.1, hpush.2.1]
    simp [initDetached]
  have hnil : (runDetached (popChain n)
      (runDetached (pushChain n) (initDetached maxD))).heapFrames = [] := by
    cases hres : (runDetached (popChain n)
        (runDetached (pushChain n) (initDetached maxD))).heapFrames with
    | nil => rfl
    | cons _ _ =>
      rw [hres] at hzero
      simp at hzero
  refine And.intro hpop.1 (And.intro hnil ?_)
  rw [hpop.2.2, hpush.2.2]
  rfl

-- Constructive negative knockout: native-stack recursion exceeds max_native_frames at depth=2048,
-- while detached heap-frame execution completes with O(1) native stack height = 1.
theorem native_rec_pushChain_height (n : Nat) (s : NativeRecVmState) :
    (runNativeRec (pushChain n) s).nativeStackHeight = s.nativeStackHeight + n := by
  induction n generalizing s with
  | zero => simp [pushChain, runNativeRec]
  | succ k ih =>
    dsimp [pushChain, runNativeRec, stepNativeRec]
    rw [ih]
    dsimp
    omega

theorem native_recursion_exceeds_max_native_frames :
    let maxNative := 512
    let maxHeap := 4096
    let depth := 2048
    let nativeInit : NativeRecVmState :=
      { nativeStackHeight := 1, maxNativeFrames := maxNative, overflowed := false }
    let nativeRes := runNativeRec (pushChain depth) nativeInit
    let detachedRes := runDetached (pushChain depth) (initDetached maxHeap)
    nativeRes.nativeStackHeight > maxNative /\
    detachedRes.trapped = false /\
    detachedRes.heapFrames.length = depth /\
    detachedRes.nativeStackHeight = 1 := by
  refine And.intro ?_ ?_
  { rw [native_rec_pushChain_height]
    decide }
  { exact detached_bounded_depth_never_traps 2048 4096 (by decide) }

-- ============================================================================
-- 8. Stratified 4-Phase HTML Event-Loop Law
-- ============================================================================

inductive EventLoopPhase where
  | turn
  | microtaskCheckpoint
  | macrotaskTimer
  | render
  deriving DecidableEq, Repr

def nextPhase : EventLoopPhase -> EventLoopPhase
  | EventLoopPhase.turn => EventLoopPhase.microtaskCheckpoint
  | EventLoopPhase.microtaskCheckpoint => EventLoopPhase.macrotaskTimer
  | EventLoopPhase.macrotaskTimer => EventLoopPhase.render
  | EventLoopPhase.render => EventLoopPhase.turn

structure TimerEntry where
  timerId : Nat
  dueMs : Nat
  evictsCache : Bool
  deriving DecidableEq, Repr

structure HtmlLoopState where
  phase : EventLoopPhase
  nowMs : Nat
  hydratedCache : Bool
  notifyCount : Nat
  microtasks : Nat
  microtaskTrapped : Bool
  timers : List TimerEntry
  renderCount : Nat
  awaitSuspended : Bool
  deriving DecidableEq, Repr

def allFutureTimers (nowMs : Nat) : List TimerEntry -> Prop
  | [] => True
  | t :: ts => nowMs < t.dueMs /\ allFutureTimers nowMs ts

def anyEvictingTimer : List TimerEntry -> Bool
  | [] => false
  | t :: ts => t.evictsCache || anyEvictingTimer ts

def stepTurnHydrateAndAwait (gcDelayMs : Nat) (s : HtmlLoopState) : HtmlLoopState :=
  let gcTimer : TimerEntry :=
    { timerId := 1, dueMs := s.nowMs + gcDelayMs, evictsCache := true }
  { s with
    phase := EventLoopPhase.microtaskCheckpoint
    hydratedCache := true
    timers := gcTimer :: s.timers
    microtasks := s.microtasks + 1
    awaitSuspended := true }

def drainMicrotaskStep (s : HtmlLoopState) : HtmlLoopState :=
  if s.microtasks == 0 then s
  else
    { s with
      microtasks := s.microtasks - 1
      notifyCount := s.notifyCount + 1 }

def runMicrotaskCheckpoint : Nat -> HtmlLoopState -> HtmlLoopState
  | 0, s =>
    { s with
      microtasks := 0
      microtaskTrapped := s.microtaskTrapped || (s.microtasks > 0)
      phase := EventLoopPhase.macrotaskTimer }
  | g + 1, s =>
    if s.microtasks == 0 then
      { s with phase := EventLoopPhase.macrotaskTimer }
    else
      runMicrotaskCheckpoint g (drainMicrotaskStep s)

def processTimerList (nowMs : Nat) (cache : Bool) :
    List TimerEntry -> Prod Bool (List TimerEntry)
  | [] => (cache, [])
  | t :: ts =>
    if t.dueMs <= nowMs then
      let nextCache := if t.evictsCache then false else cache
      processTimerList nowMs nextCache ts
    else
      let rest := processTimerList nowMs cache ts
      (rest.1, t :: rest.2)

def stepMacrotaskTimer (s : HtmlLoopState) : HtmlLoopState :=
  let res := processTimerList s.nowMs s.hydratedCache s.timers
  { s with
    phase := EventLoopPhase.render
    hydratedCache := res.1
    timers := res.2 }

def stepRenderPhase (s : HtmlLoopState) : HtmlLoopState :=
  { s with
    phase := EventLoopPhase.turn
    renderCount := s.renderCount + 1 }

def runStratifiedCycle (guard : Nat) (s : HtmlLoopState) : HtmlLoopState :=
  stepRenderPhase (stepMacrotaskTimer (runMicrotaskCheckpoint guard s))

-- Constructive negative knockout model: premature timer drain during await ignores
-- future deadlines (dueMs > nowMs) and fires pending timers inside microtask drain.
def prematureAwaitDrain (guard : Nat) (s : HtmlLoopState) : HtmlLoopState :=
  let afterMicro := runMicrotaskCheckpoint guard s
  let evicted := anyEvictingTimer afterMicro.timers
  { afterMicro with
    hydratedCache := if evicted then false else afterMicro.hydratedCache
    timers := [] }

theorem nextPhase_four_cycle (p : EventLoopPhase) :
    nextPhase (nextPhase (nextPhase (nextPhase p))) = p := by
  cases p <;> rfl

theorem drainMicrotaskStep_preserves_timers (s : HtmlLoopState) :
    (drainMicrotaskStep s).timers = s.timers := by
  unfold drainMicrotaskStep
  split <;> rfl

theorem drainMicrotaskStep_preserves_cache (s : HtmlLoopState) :
    (drainMicrotaskStep s).hydratedCache = s.hydratedCache := by
  unfold drainMicrotaskStep
  split <;> rfl

theorem microtaskCheckpoint_preserves_timers (guard : Nat) (s : HtmlLoopState) :
    (runMicrotaskCheckpoint guard s).timers = s.timers := by
  induction guard generalizing s with
  | zero => rfl
  | succ g ih =>
    unfold runMicrotaskCheckpoint
    split
    { rfl }
    { rw [ih (drainMicrotaskStep s), drainMicrotaskStep_preserves_timers s] }

theorem microtaskCheckpoint_preserves_cache (guard : Nat) (s : HtmlLoopState) :
    (runMicrotaskCheckpoint guard s).hydratedCache = s.hydratedCache := by
  induction guard generalizing s with
  | zero => rfl
  | succ g ih =>
    unfold runMicrotaskCheckpoint
    split
    { rfl }
    { rw [ih (drainMicrotaskStep s), drainMicrotaskStep_preserves_cache s] }

theorem microtaskCheckpoint_preserves_nowMs (guard : Nat) (s : HtmlLoopState) :
    (runMicrotaskCheckpoint guard s).nowMs = s.nowMs := by
  induction guard generalizing s with
  | zero => rfl
  | succ g ih =>
    unfold runMicrotaskCheckpoint
    split
    { rfl }
    { have hdn : (drainMicrotaskStep s).nowMs = s.nowMs := by
        unfold drainMicrotaskStep
        split <;> rfl
      rw [ih (drainMicrotaskStep s), hdn] }

theorem microtaskCheckpoint_preserves_renderCount (guard : Nat) (s : HtmlLoopState) :
    (runMicrotaskCheckpoint guard s).renderCount = s.renderCount := by
  induction guard generalizing s with
  | zero => rfl
  | succ g ih =>
    unfold runMicrotaskCheckpoint
    split
    { rfl }
    { have hdr : (drainMicrotaskStep s).renderCount = s.renderCount := by
        unfold drainMicrotaskStep
        split <;> rfl
      rw [ih (drainMicrotaskStep s), hdr] }

theorem microtaskCheckpoint_bounded_completes (guard : Nat) (s : HtmlLoopState)
    (hle : s.microtasks <= guard)
    (htrap : s.microtaskTrapped = false) :
    let res := runMicrotaskCheckpoint guard s
    res.microtasks = 0 /\
    res.microtaskTrapped = false /\
    res.notifyCount = s.notifyCount + s.microtasks /\
    res.phase = EventLoopPhase.macrotaskTimer := by
  induction guard generalizing s with
  | zero =>
    have hzero : s.microtasks = 0 := by omega
    simp [runMicrotaskCheckpoint, hzero, htrap]
  | succ g ih =>
    by_cases hdone : s.microtasks = 0
    { simp [runMicrotaskCheckpoint, hdone, htrap] }
    { have hne : (s.microtasks == 0) = false := beq_false_of_ne hdone
      have hstep : drainMicrotaskStep s =
          { s with microtasks := s.microtasks - 1, notifyCount := s.notifyCount + 1 } := by
        unfold drainMicrotaskStep
        simp [hne]
      have hih := ih (drainMicrotaskStep s) (by rw [hstep]; dsimp; omega)
        (by rw [hstep]; exact htrap)
      have hrun : runMicrotaskCheckpoint (g + 1) s =
          runMicrotaskCheckpoint g (drainMicrotaskStep s) := by
        conv => lhs; unfold runMicrotaskCheckpoint
        simp [hne]
      rw [hrun]
      refine And.intro hih.1 (And.intro hih.2.1 (And.intro ?_ hih.2.2.2))
      rw [hih.2.2.1, hstep]
      dsimp
      omega }

theorem microtaskCheckpoint_runaway_traps_cleanly (guard : Nat) (s : HtmlLoopState)
    (hgt : guard < s.microtasks) :
    let res := runMicrotaskCheckpoint guard s
    res.microtasks = 0 /\
    res.microtaskTrapped = true /\
    res.phase = EventLoopPhase.macrotaskTimer := by
  induction guard generalizing s with
  | zero =>
    simp [runMicrotaskCheckpoint, hgt]
  | succ g ih =>
    have hne : (s.microtasks == 0) = false := beq_false_of_ne (by omega)
    have hstep : drainMicrotaskStep s =
        { s with microtasks := s.microtasks - 1, notifyCount := s.notifyCount + 1 } := by
      unfold drainMicrotaskStep
      simp [hne]
    have hih := ih (drainMicrotaskStep s) (by rw [hstep]; dsimp; omega)
    have hrun : runMicrotaskCheckpoint (g + 1) s =
        runMicrotaskCheckpoint g (drainMicrotaskStep s) := by
      conv => lhs; unfold runMicrotaskCheckpoint
      simp [hne]
    rw [hrun]
    exact hih

theorem processTimerList_preserves_future (nowMs : Nat) (cache : Bool) (ts : List TimerEntry)
    (hfut : allFutureTimers nowMs ts) :
    processTimerList nowMs cache ts = (cache, ts) := by
  induction ts with
  | nil => rfl
  | cons t rest ih =>
    simp [allFutureTimers] at hfut
    have hnot : Not (t.dueMs <= nowMs) := by omega
    unfold processTimerList
    simp [hnot, ih hfut.2]

theorem processTimerList_false_stays_false (nowMs : Nat) (ts : List TimerEntry) :
    (processTimerList nowMs false ts).1 = false := by
  induction ts with
  | nil => rfl
  | cons t rest ih =>
    unfold processTimerList
    split
    { have hnext : (if t.evictsCache then false else false) = false := by
        cases t.evictsCache <;> rfl
      rw [hnext]
      exact ih }
    { exact ih }

theorem stratified_cycle_preserves_cache_across_await (guard gcDelayMs : Nat)
    (s : HtmlLoopState)
    (hpos : 0 < gcDelayMs)
    (hfut : allFutureTimers s.nowMs s.timers)
    (hle : s.microtasks + 1 <= guard)
    (htrap : s.microtaskTrapped = false) :
    let afterTurn := stepTurnHydrateAndAwait gcDelayMs s
    let res := runStratifiedCycle guard afterTurn
    res.hydratedCache = true /\
    res.notifyCount = s.notifyCount + s.microtasks + 1 /\
    res.microtaskTrapped = false /\
    res.renderCount = s.renderCount + 1 /\
    res.phase = EventLoopPhase.turn := by
  let afterTurn := stepTurnHydrateAndAwait gcDelayMs s
  have hm := microtaskCheckpoint_bounded_completes guard afterTurn
    (by simp [afterTurn, stepTurnHydrateAndAwait, hle])
    (by simp [afterTurn, stepTurnHydrateAndAwait, htrap])
  have hmc : (runMicrotaskCheckpoint guard afterTurn).hydratedCache = true := by
    rw [microtaskCheckpoint_preserves_cache]
    rfl
  have hmt : (runMicrotaskCheckpoint guard afterTurn).timers = afterTurn.timers :=
    microtaskCheckpoint_preserves_timers guard afterTurn
  have hfutAfter : allFutureTimers afterTurn.nowMs afterTurn.timers := by
    simp [afterTurn, stepTurnHydrateAndAwait, allFutureTimers]
    exact And.intro (by omega) hfut
  have hnowEq : (runMicrotaskCheckpoint guard afterTurn).nowMs = afterTurn.nowMs :=
    microtaskCheckpoint_preserves_nowMs guard afterTurn
  have hproc : processTimerList (runMicrotaskCheckpoint guard afterTurn).nowMs
      (runMicrotaskCheckpoint guard afterTurn).hydratedCache
      (runMicrotaskCheckpoint guard afterTurn).timers = (true, afterTurn.timers) := by
    rw [hnowEq, hmc, hmt]
    exact processTimerList_preserves_future afterTurn.nowMs true afterTurn.timers hfutAfter
  have hmacCache : (stepMacrotaskTimer (runMicrotaskCheckpoint guard afterTurn)).hydratedCache =
      true := by
    unfold stepMacrotaskTimer
    rw [hproc]
  have hmacNotify : (stepMacrotaskTimer (runMicrotaskCheckpoint guard afterTurn)).notifyCount =
      s.notifyCount + s.microtasks + 1 := by
    unfold stepMacrotaskTimer
    dsimp
    rw [hm.2.2.1]
    simp [afterTurn, stepTurnHydrateAndAwait, Nat.add_assoc]
  have hmacTrap : (stepMacrotaskTimer (runMicrotaskCheckpoint guard afterTurn)).microtaskTrapped =
      false := by
    unfold stepMacrotaskTimer
    exact hm.2.1
  have hmacRender : (stepMacrotaskTimer (runMicrotaskCheckpoint guard afterTurn)).renderCount =
      s.renderCount := by
    unfold stepMacrotaskTimer
    dsimp
    exact microtaskCheckpoint_preserves_renderCount guard afterTurn
  unfold runStratifiedCycle stepRenderPhase
  refine And.intro hmacCache (And.intro hmacNotify (And.intro hmacTrap (And.intro ?_ rfl)))
  dsimp
  rw [hmacRender]

theorem macrotaskTimer_evicts_cache_at_deadline (nowMs : Nat) (t : TimerEntry)
    (rest : List TimerEntry)
    (hdue : t.dueMs <= nowMs)
    (hev : t.evictsCache = true) :
    (processTimerList nowMs true (t :: rest)).1 = false := by
  unfold processTimerList
  simp [hdue, hev]
  exact processTimerList_false_stays_false nowMs rest

-- Constructive negative knockout: premature timer drain during await synchronously fires
-- the 300000ms GC timer and evicts the hydrated query cache mid-turn.
theorem premature_timer_drain_during_await_evicts_cache :
    let init : HtmlLoopState :=
      { phase := EventLoopPhase.turn, nowMs := 0, hydratedCache := false,
        notifyCount := 1, microtasks := 0, microtaskTrapped := false,
        timers := [], renderCount := 0, awaitSuspended := false }
    let afterTurn := stepTurnHydrateAndAwait 300000 init
    let stratified := runStratifiedCycle 1024 afterTurn
    let premature := prematureAwaitDrain 1024 afterTurn
    stratified.hydratedCache = true /\
    stratified.timers.length = 1 /\
    premature.hydratedCache = false /\
    premature.timers.length = 0 /\
    Not (stratified.hydratedCache = premature.hydratedCache) := by
  decide

-- ============================================================================
-- 9. Single-Arena Functorial Equivalence Law
-- ============================================================================

structure ArenaHandle where
  docId : Nat
  nodeId : Nat
  deriving DecidableEq, Repr

inductive ArenaNodeKind where
  | document
  | documentFragment
  | element
  | text
  deriving DecidableEq, Repr

structure ArenaNode where
  docId : Nat
  nodeId : Nat
  kind : ArenaNodeKind
  tag : String
  idAttr : String
  parent : Option Nat
  children : List Nat
  hrefPath : String
  deriving DecidableEq, Repr

structure DomArena where
  rootDocId : Nat
  rootNodeId : Nat
  nodes : List ArenaNode
  deriving DecidableEq, Repr

def findArenaNode (nodes : List ArenaNode) (docId nodeId : Nat) : Option ArenaNode :=
  match nodes with
  | [] => none
  | n :: rest =>
    if n.docId == docId && n.nodeId == nodeId then some n
    else findArenaNode rest docId nodeId

def isConnectedFuel (arena : DomArena) : Nat -> ArenaHandle -> Bool
  | 0, _ => false
  | fuel + 1, h =>
    if h.docId != arena.rootDocId then false
    else if h.nodeId == arena.rootNodeId then true
    else
      match findArenaNode arena.nodes h.docId h.nodeId with
      | none => false
      | some n =>
        match n.parent with
        | none => false
        | some pid => isConnectedFuel arena fuel { docId := h.docId, nodeId := pid }

def isConnectedArena (arena : DomArena) (h : ArenaHandle) : Bool :=
  isConnectedFuel arena (arena.nodes.length + 1) h

inductive WebIdlOp where
  | tagName
  | getAttributeId
  | childCount
  | queryByTag (qTag : String)
  | queryById (qId : String)
  | urlPathname
  | appendChildTag (childTag : String)
  | isConnected
  deriving DecidableEq, Repr

inductive WebIdlResult where
  | str (v : String)
  | nat (v : Nat)
  | bool (v : Bool)
  | optNode (v : Option Nat)
  | missing
  deriving DecidableEq, Repr

def findChildByTag (nodes : List ArenaNode) (docId : Nat)
    (cids : List Nat) (qTag : String) : Option Nat :=
  match cids with
  | [] => none
  | cid :: rest =>
    match findArenaNode nodes docId cid with
    | some ch =>
      if ch.tag == qTag then some cid
      else findChildByTag nodes docId rest qTag
    | none => findChildByTag nodes docId rest qTag

def findChildById (nodes : List ArenaNode) (docId : Nat)
    (cids : List Nat) (qId : String) : Option Nat :=
  match cids with
  | [] => none
  | cid :: rest =>
    match findArenaNode nodes docId cid with
    | some ch =>
      if ch.idAttr == qId then some cid
      else findChildById nodes docId rest qId
    | none => findChildById nodes docId rest qId

def dispatchArena (arena : DomArena) (op : WebIdlOp) (h : ArenaHandle) : WebIdlResult :=
  match op with
  | WebIdlOp.isConnected => WebIdlResult.bool (isConnectedArena arena h)
  | _ =>
    match findArenaNode arena.nodes h.docId h.nodeId with
    | none => WebIdlResult.missing
    | some n =>
      match op with
      | WebIdlOp.tagName => WebIdlResult.str n.tag
      | WebIdlOp.getAttributeId => WebIdlResult.str n.idAttr
      | WebIdlOp.childCount => WebIdlResult.nat n.children.length
      | WebIdlOp.queryByTag qt =>
        WebIdlResult.optNode (findChildByTag arena.nodes h.docId n.children qt)
      | WebIdlOp.queryById qi =>
        WebIdlResult.optNode (findChildById arena.nodes h.docId n.children qi)
      | WebIdlOp.urlPathname => WebIdlResult.str n.hrefPath
      | WebIdlOp.appendChildTag ctag =>
        if ctag == "" then WebIdlResult.nat n.children.length
        else WebIdlResult.nat (n.children.length + 1)
      | WebIdlOp.isConnected => WebIdlResult.bool (isConnectedArena arena h)

structure NodeSpec where
  tag : String
  idAttr : String
  hrefPath : String
  childTag : String
  childId : String
  deriving DecidableEq, Repr

def embedLive (spec : NodeSpec) : Prod DomArena ArenaHandle :=
  let root : ArenaNode :=
    { docId := 0, nodeId := 0, kind := ArenaNodeKind.document,
      tag := "#document", idAttr := "", parent := none,
      children := [1], hrefPath := "" }
  let parentElem : ArenaNode :=
    { docId := 0, nodeId := 1, kind := ArenaNodeKind.element,
      tag := spec.tag, idAttr := spec.idAttr, parent := some 0,
      children := [2], hrefPath := spec.hrefPath }
  let childElem : ArenaNode :=
    { docId := 0, nodeId := 2, kind := ArenaNodeKind.element,
      tag := spec.childTag, idAttr := spec.childId, parent := some 1,
      children := [], hrefPath := "" }
  ({ rootDocId := 0, rootNodeId := 0, nodes := [root, parentElem, childElem] },
   { docId := 0, nodeId := 1 })

def embedDetached (detDocId : Nat) (spec : NodeSpec) : Prod DomArena ArenaHandle :=
  let root : ArenaNode :=
    { docId := 0, nodeId := 0, kind := ArenaNodeKind.document,
      tag := "#document", idAttr := "", parent := none,
      children := [], hrefPath := "" }
  let parentElem : ArenaNode :=
    { docId := detDocId, nodeId := 1, kind := ArenaNodeKind.element,
      tag := spec.tag, idAttr := spec.idAttr, parent := none,
      children := [2], hrefPath := spec.hrefPath }
  let childElem : ArenaNode :=
    { docId := detDocId, nodeId := 2, kind := ArenaNodeKind.element,
      tag := spec.childTag, idAttr := spec.childId, parent := some 1,
      children := [], hrefPath := "" }
  ({ rootDocId := 0, rootNodeId := 0, nodes := [root, parentElem, childElem] },
   { docId := detDocId, nodeId := 1 })

def dispatchLive (op : WebIdlOp) (spec : NodeSpec) : WebIdlResult :=
  let pair := embedLive spec
  dispatchArena pair.1 op pair.2

def dispatchDetached (detDocId : Nat) (op : WebIdlOp) (spec : NodeSpec) : WebIdlResult :=
  let pair := embedDetached detDocId spec
  dispatchArena pair.1 op pair.2

def ChildSlotMatch (arena : DomArena) (h1 h2 : ArenaHandle)
    (cids1 cids2 : List Nat) : Prop :=
  cids1.length = cids2.length /\
  (forall qt, findChildByTag arena.nodes h1.docId cids1 qt =
              findChildByTag arena.nodes h2.docId cids2 qt) /\
  (forall qi, findChildById arena.nodes h1.docId cids1 qi =
              findChildById arena.nodes h2.docId cids2 qi)

def SubtreePayloadEquiv (arena : DomArena) (h1 h2 : ArenaHandle) : Prop :=
  exists n1 n2 : ArenaNode,
    findArenaNode arena.nodes h1.docId h1.nodeId = some n1 /\
    findArenaNode arena.nodes h2.docId h2.nodeId = some n2 /\
    n1.tag = n2.tag /\
    n1.idAttr = n2.idAttr /\
    n1.hrefPath = n2.hrefPath /\
    ChildSlotMatch arena h1 h2 n1.children n2.children

theorem dispatchArena_functorial_equiv (arena : DomArena) (h1 h2 : ArenaHandle)
    (op : WebIdlOp)
    (hnon : Not (op = WebIdlOp.isConnected))
    (heq : SubtreePayloadEquiv arena h1 h2) :
    dispatchArena arena op h1 = dispatchArena arena op h2 := by
  cases heq with
  | intro n1 hr1 =>
    cases hr1 with
    | intro n2 hr2 =>
      have hf1 := hr2.1
      have hf2 := hr2.2.1
      have htag := hr2.2.2.1
      have hid := hr2.2.2.2.1
      have hhref := hr2.2.2.2.2.1
      have hlen := hr2.2.2.2.2.2.1
      have hqt := hr2.2.2.2.2.2.2.1
      have hqi := hr2.2.2.2.2.2.2.2
      cases op with
      | tagName => simp [dispatchArena, hf1, hf2, htag]
      | getAttributeId => simp [dispatchArena, hf1, hf2, hid]
      | childCount => simp [dispatchArena, hf1, hf2, hlen]
      | queryByTag qt => simp [dispatchArena, hf1, hf2, hqt qt]
      | queryById qi => simp [dispatchArena, hf1, hf2, hqi qi]
      | urlPathname => simp [dispatchArena, hf1, hf2, hhref]
      | appendChildTag ctag => simp [dispatchArena, hf1, hf2, hlen]
      | isConnected => exact False.elim (hnon rfl)

theorem embedLive_isConnected (spec : NodeSpec) :
    dispatchLive WebIdlOp.isConnected spec = WebIdlResult.bool true := by
  rfl

theorem embedDetached_not_connected (detDocId : Nat) (spec : NodeSpec) :
    dispatchDetached detDocId WebIdlOp.isConnected spec = WebIdlResult.bool false := by
  cases detDocId with
  | zero => rfl
  | succ k =>
    unfold dispatchDetached embedDetached dispatchArena isConnectedArena isConnectedFuel
    simp

theorem isConnected_separates_live_from_detached (detDocId : Nat) (spec : NodeSpec) :
    Not (dispatchLive WebIdlOp.isConnected spec =
         dispatchDetached detDocId WebIdlOp.isConnected spec) := by
  rw [embedLive_isConnected, embedDetached_not_connected]
  intro h
  cases h

theorem embedLive_find_parent (spec : NodeSpec) :
    findArenaNode (embedLive spec).1.nodes (embedLive spec).2.docId
      (embedLive spec).2.nodeId =
      some { docId := 0, nodeId := 1, kind := ArenaNodeKind.element,
             tag := spec.tag, idAttr := spec.idAttr, parent := some 0,
             children := [2], hrefPath := spec.hrefPath } := by
  rfl

theorem embedDetached_find_parent (detDocId : Nat) (spec : NodeSpec) :
    findArenaNode (embedDetached detDocId spec).1.nodes
      (embedDetached detDocId spec).2.docId
      (embedDetached detDocId spec).2.nodeId =
      some { docId := detDocId, nodeId := 1, kind := ArenaNodeKind.element,
             tag := spec.tag, idAttr := spec.idAttr, parent := none,
             children := [2], hrefPath := spec.hrefPath } := by
  simp [embedDetached, findArenaNode]

theorem embedLive_find_child (spec : NodeSpec) :
    findArenaNode (embedLive spec).1.nodes (embedLive spec).2.docId 2 =
      some { docId := 0, nodeId := 2, kind := ArenaNodeKind.element,
             tag := spec.childTag, idAttr := spec.childId, parent := some 1,
             children := [], hrefPath := "" } := by
  rfl

theorem embedDetached_find_child (detDocId : Nat) (spec : NodeSpec) :
    findArenaNode (embedDetached detDocId spec).1.nodes
      (embedDetached detDocId spec).2.docId 2 =
      some { docId := detDocId, nodeId := 2, kind := ArenaNodeKind.element,
             tag := spec.childTag, idAttr := spec.childId, parent := some 1,
             children := [], hrefPath := "" } := by
  simp [embedDetached, findArenaNode]

theorem dispatch_live_eq_detached_all_non_conn
    (detDocId : Nat) (op : WebIdlOp) (spec : NodeSpec)
    (hnon : Not (op = WebIdlOp.isConnected)) :
    dispatchLive op spec = dispatchDetached detDocId op spec := by
  have hpLive := embedLive_find_parent spec
  have hpDet := embedDetached_find_parent detDocId spec
  have hcLive := embedLive_find_child spec
  have hcDet := embedDetached_find_child detDocId spec
  cases op with
  | tagName =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
  | getAttributeId =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
  | childCount =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
  | queryByTag qt =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
    dsimp [findChildByTag]
    rw [hcLive, hcDet]
  | queryById qi =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
    dsimp [findChildById]
    rw [hcLive, hcDet]
  | urlPathname =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
  | appendChildTag ctag =>
    dsimp [dispatchLive, dispatchDetached, dispatchArena]
    rw [hpLive, hpDet]
  | isConnected => exact False.elim (hnon rfl)

theorem dispatch_live_eq_detached_url_utils (detDocId : Nat) (spec : NodeSpec) :
    dispatchLive WebIdlOp.urlPathname spec =
    dispatchDetached detDocId WebIdlOp.urlPathname spec :=
  dispatch_live_eq_detached_all_non_conn detDocId WebIdlOp.urlPathname spec (by
    intro h; cases h)

theorem dispatch_live_eq_detached_selector
    (detDocId : Nat) (qt qi : String) (spec : NodeSpec) :
    dispatchLive (WebIdlOp.queryByTag qt) spec =
      dispatchDetached detDocId (WebIdlOp.queryByTag qt) spec /\
    dispatchLive (WebIdlOp.queryById qi) spec =
      dispatchDetached detDocId (WebIdlOp.queryById qi) spec :=
  And.intro
    (dispatch_live_eq_detached_all_non_conn detDocId (WebIdlOp.queryByTag qt) spec (by
      intro h; cases h))
    (dispatch_live_eq_detached_all_non_conn detDocId (WebIdlOp.queryById qi) spec (by
      intro h; cases h))

-- Constructive negative knockout: dual-representation dispatch (ElemId vs detached ObjId)
-- diverges on detached URLUtils and selector lookups that unified DomArena handles identically.
inductive DualRepr where
  | elemId
  | objId
  deriving DecidableEq, Repr

def dualDispatch (repr : DualRepr) (op : WebIdlOp) (spec : NodeSpec) : WebIdlResult :=
  match repr with
  | DualRepr.elemId => dispatchLive op spec
  | DualRepr.objId =>
    match op with
    | WebIdlOp.urlPathname => WebIdlResult.missing
    | WebIdlOp.queryById _ => WebIdlResult.missing
    | _ => dispatchDetached 1 op spec

theorem dual_repr_diverges_on_detached_url_utils :
    let anchorSpec : NodeSpec :=
      { tag := "A", idAttr := "nav-link", hrefPath := "/docs/guide",
        childTag := "SPAN", childId := "badge" }
    dispatchLive WebIdlOp.urlPathname anchorSpec = WebIdlResult.str "/docs/guide" /\
    dispatchDetached 1 WebIdlOp.urlPathname anchorSpec = WebIdlResult.str "/docs/guide" /\
    dualDispatch DualRepr.objId WebIdlOp.urlPathname anchorSpec = WebIdlResult.missing /\
    Not (dualDispatch DualRepr.elemId WebIdlOp.urlPathname anchorSpec =
         dualDispatch DualRepr.objId WebIdlOp.urlPathname anchorSpec) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl ?_))
  intro h
  cases h

theorem dual_repr_diverges_on_detached_selector :
    let cardSpec : NodeSpec :=
      { tag := "DIV", idAttr := "card", hrefPath := "",
        childTag := "SPAN", childId := "badge" }
    dispatchLive (WebIdlOp.queryById "badge") cardSpec = WebIdlResult.optNode (some 2) /\
    dispatchDetached 1 (WebIdlOp.queryById "badge") cardSpec = WebIdlResult.optNode (some 2) /\
    dualDispatch DualRepr.objId (WebIdlOp.queryById "badge") cardSpec = WebIdlResult.missing /\
    Not (dualDispatch DualRepr.elemId (WebIdlOp.queryById "badge") cardSpec =
         dualDispatch DualRepr.objId (WebIdlOp.queryById "badge") cardSpec) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl ?_))
  intro h
  cases h

-- ============================================================================
-- 10. Primordial-Only Prototype Pollution Guard & Non-Autoimmune Tolerance
-- ============================================================================

abbrev ObjId := Nat
abbrev Key := String
abbrev Val := Nat

inductive GuardResult (alpha : Type) where
  | ok (val : alpha)
  | prototypePollutionBlocked
  deriving DecidableEq, Repr

abbrev PropWrite := Prod ObjId (Prod Key Val)

structure HeapState where
  isPrimordial : ObjId -> Bool
  props : ObjId -> Key -> Option Val

def writeProp (st : HeapState) (o : ObjId) (k : Key) (v : Val) :
    GuardResult HeapState :=
  if st.isPrimordial o then
    GuardResult.prototypePollutionBlocked
  else
    GuardResult.ok
      { isPrimordial := st.isPrimordial
      , props := fun o' k' =>
          if o' == o && k' == k then some v else st.props o' k' }

def stepWrite (st : HeapState) (w : PropWrite) : GuardResult HeapState :=
  writeProp st w.1 w.2.1 w.2.2

def applyWriteSeq (st : HeapState) : List PropWrite -> HeapState
  | [] => st
  | w :: rest =>
    match stepWrite st w with
    | GuardResult.ok st' => applyWriteSeq st' rest
    | GuardResult.prototypePollutionBlocked => applyWriteSeq st rest

def PrimordialsPreserved (st0 st1 : HeapState) : Prop :=
  st1.isPrimordial = st0.isPrimordial /\
  forall o k, st0.isPrimordial o = true -> st1.props o k = st0.props o k

theorem writeProp_primordial_traps (st : HeapState) (o : ObjId) (k : Key) (v : Val)
    (hp : st.isPrimordial o = true) :
    writeProp st o k v = GuardResult.prototypePollutionBlocked := by
  simp [writeProp, hp]

theorem writeProp_ok_preserves_primordials (st st' : HeapState)
    (o : ObjId) (k : Key) (v : Val)
    (hok : writeProp st o k v = GuardResult.ok st') :
    PrimordialsPreserved st st' := by
  unfold writeProp at hok
  split at hok
  { cases hok }
  { next hnp =>
    cases hok
    refine And.intro rfl ?_
    intro p kp hp
    have hne : (p == o) = false := by
      cases hpo : (p == o) with
      | false => rfl
      | true =>
        have heq : p = o := beq_iff_eq.mp hpo
        subst heq
        rw [hp] at hnp
        exact False.elim (hnp rfl)
    simp [hne] }

theorem stepWrite_preserves_primordials (st st' : HeapState) (w : PropWrite)
    (hok : stepWrite st w = GuardResult.ok st') :
    PrimordialsPreserved st st' :=
  writeProp_ok_preserves_primordials st st' w.1 w.2.1 w.2.2 hok

theorem applyWriteSeq_preserves_primordials (st : HeapState) (ws : List PropWrite) :
    PrimordialsPreserved st (applyWriteSeq st ws) := by
  induction ws generalizing st with
  | nil =>
    exact And.intro rfl (fun _ _ _ => rfl)
  | cons w rest ih =>
    unfold applyWriteSeq
    cases hs : stepWrite st w with
    | prototypePollutionBlocked =>
      exact ih st
    | ok st1 =>
      have h1 := stepWrite_preserves_primordials st st1 w hs
      have h2 := ih st1
      refine And.intro (Eq.trans h2.1 h1.1) ?_
      intro o k hp
      have hp1 : st1.isPrimordial o = true := by
        rw [h1.1]
        exact hp
      exact Eq.trans (h2.2 o k hp1) (h1.2 o k hp)

theorem writeProp_non_primordial_succeeds (st : HeapState) (o : ObjId) (k : Key) (v : Val)
    (hnp : st.isPrimordial o = false) :
    exists st',
      writeProp st o k v = GuardResult.ok st' /\
      st'.props o k = some v /\
      PrimordialsPreserved st st' := by
  have hnot : Not (st.isPrimordial o = true) := by
    rw [hnp]
    intro h
    cases h
  let st' : HeapState :=
    { isPrimordial := st.isPrimordial
    , props := fun o' k' =>
        if o' == o && k' == k then some v else st.props o' k' }
  have hok : writeProp st o k v = GuardResult.ok st' := by
    simp [writeProp, hnp, st']
  refine Exists.intro st' (And.intro hok (And.intro ?_ ?_))
  { simp [st'] }
  { exact writeProp_ok_preserves_primordials st st' o k v hok }

theorem writeProp_non_primordial_commutes_primordial_read
    (st : HeapState) (o p : ObjId) (k kp : Key) (v : Val)
    (hnp : st.isPrimordial o = false)
    (hp : st.isPrimordial p = true) :
    exists st',
      writeProp st o k v = GuardResult.ok st' /\
      st'.props p kp = st.props p kp := by
  have hres := writeProp_non_primordial_succeeds st o k v hnp
  cases hres with
  | intro st' hs =>
    exact Exists.intro st' (And.intro hs.1 (hs.2.2.2 p kp hp))

theorem writeProp_user_dunder_proto_and_ctor_succeed
    (st : HeapState) (o : ObjId) (v1 v2 : Val)
    (hnp : st.isPrimordial o = false) :
    (exists st1, writeProp st o "__proto__" v1 = GuardResult.ok st1 /\
                 st1.props o "__proto__" = some v1) /\
    (exists st2, writeProp st o "constructor" v2 = GuardResult.ok st2 /\
                 st2.props o "constructor" = some v2) := by
  have ha := writeProp_non_primordial_succeeds st o "__proto__" v1 hnp
  have hb := writeProp_non_primordial_succeeds st o "constructor" v2 hnp
  cases ha with
  | intro s1 h1 =>
    cases hb with
    | intro s2 h2 =>
      exact And.intro
        (Exists.intro s1 (And.intro h1.1 h1.2.1))
        (Exists.intro s2 (And.intro h2.1 h2.2.1))

-- Paired negative knockouts:
-- (1) Removing isPrimordial allows mutation of primordial objects.
-- (2) Replacing isPrimordial with key-name-only blocking falsely traps user
--     writes AND fails to protect primordials against non-forbidden keys.

def unguardedWriteProp (st : HeapState) (o : ObjId) (k : Key) (v : Val) :
    GuardResult HeapState :=
  GuardResult.ok
    { isPrimordial := st.isPrimordial
    , props := fun o' k' =>
        if o' == o && k' == k then some v else st.props o' k' }

def isForbiddenPropKey (k : Key) : Bool :=
  k == "__proto__" || k == "prototype" || k == "constructor"

def keyOnlyWriteProp (st : HeapState) (o : ObjId) (k : Key) (v : Val) :
    GuardResult HeapState :=
  if isForbiddenPropKey k then
    GuardResult.prototypePollutionBlocked
  else
    unguardedWriteProp st o k v

theorem unguarded_write_breaks_primordial_immutability :
    let st0 : HeapState :=
      { isPrimordial := fun o => o == 0, props := fun _ _ => none }
    st0.isPrimordial 0 = true /\
    writeProp st0 0 "__proto__" 7 = GuardResult.prototypePollutionBlocked /\
    exists st1,
      unguardedWriteProp st0 0 "__proto__" 7 = GuardResult.ok st1 /\
      Not (st1.props 0 "__proto__" = st0.props 0 "__proto__") := by
  refine And.intro rfl (And.intro rfl ?_)
  refine Exists.intro
    { isPrimordial := fun o => o == 0
    , props := fun o' k' => if o' == 0 && k' == "__proto__" then some 7 else none }
    (And.intro rfl ?_)
  intro h
  simp at h

theorem key_blacklist_falsely_blocks_user_proto_and_ctor :
    let st0 : HeapState :=
      { isPrimordial := fun o => o == 0, props := fun _ _ => none }
    st0.isPrimordial 1 = false /\
    keyOnlyWriteProp st0 1 "__proto__" 9 = GuardResult.prototypePollutionBlocked /\
    keyOnlyWriteProp st0 1 "constructor" 11 = GuardResult.prototypePollutionBlocked /\
    Not (writeProp st0 1 "__proto__" 9 = GuardResult.prototypePollutionBlocked) /\
    Not (writeProp st0 1 "constructor" 11 = GuardResult.prototypePollutionBlocked) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl (And.intro ?_ ?_)))
  { intro h; cases h }
  { intro h; cases h }

theorem key_blacklist_leaks_primordial_non_forbidden_key :
    let st0 : HeapState :=
      { isPrimordial := fun o => o == 0, props := fun _ _ => none }
    st0.isPrimordial 0 = true /\
    writeProp st0 0 "toString" 42 = GuardResult.prototypePollutionBlocked /\
    exists st1,
      keyOnlyWriteProp st0 0 "toString" 42 = GuardResult.ok st1 /\
      st1.props 0 "toString" = some 42 /\
      Not (st1.props 0 "toString" = st0.props 0 "toString") := by
  refine And.intro rfl (And.intro rfl ?_)
  refine Exists.intro
    { isPrimordial := fun o => o == 0
    , props := fun o' k' => if o' == 0 && k' == "toString" then some 42 else none }
    (And.intro rfl (And.intro rfl ?_))
  intro h
  simp at h

-- ============================================================================
-- 11. Small-Step Re-Entrant Guest+Host Machine, Minimal Host-Trace Replay,
--     Uncatchable Trap Non-Fallthrough & Disjoint DOM Confluence
-- ============================================================================

abbrev DomMem := Nat -> Nat

def domWriteFn (dom : DomMem) (node val : Nat) : DomMem :=
  fun n => if n == node then val else dom n

def regWriteFn (regs : Nat -> Nat) (dst val : Nat) : Nat -> Nat :=
  fun r => if r == dst then val else regs r

inductive Frame where
  | callRet (retPc : Nat)
  | catchHandler (handlerPc : Nat)
  deriving DecidableEq, Repr

structure HostMachineState where
  pc : Nat
  regs : Nat -> Nat
  dom : DomMem
  frames : List Frame
  trapped : Bool

structure HostReply where
  retVal : Nat
  mutNode : Nat
  mutVal : Nat
  fireListener : Bool
  deriving DecidableEq, Repr

inductive Instr where
  | nop
  | setReg (dst val : Nat)
  | domRead (node dst : Nat)
  | domWrite (node src : Nat)
  | hostCall (capId dst listenerPc : Nat)
  | branchIf (reg target : Nat)
  | pushCatch (handlerPc : Nat)
  | popCatch
  | throwCatchable
  | returnFrame
  | hostTrap (code : Nat)
  | halt
  deriving DecidableEq, Repr

abbrev Program := Nat -> Instr
abbrev HostOracle := Nat -> Nat -> DomMem -> HostReply

def applyHostReply (st : HostMachineState) (dst listenerPc : Nat)
    (reply : HostReply) : HostMachineState :=
  let regs' := regWriteFn st.regs dst reply.retVal
  let dom' := domWriteFn st.dom reply.mutNode reply.mutVal
  if reply.fireListener then
    { pc := listenerPc
    , regs := regs'
    , dom := dom'
    , frames := Frame.callRet (st.pc + 1) :: st.frames
    , trapped := false }
  else
    { pc := st.pc + 1
    , regs := regs'
    , dom := dom'
    , frames := st.frames
    , trapped := false }

def unwindToCatch : List Frame -> Option (Prod Nat (List Frame))
  | [] => none
  | Frame.catchHandler hpc :: rest => some (hpc, rest)
  | Frame.callRet _ :: rest => unwindToCatch rest

def popTopCatch : List Frame -> List Frame
  | Frame.catchHandler _ :: rest => rest
  | fs => fs

def stepGuestNonHost (ins : Instr) (st : HostMachineState) : HostMachineState :=
  match ins with
  | Instr.nop => { st with pc := st.pc + 1 }
  | Instr.setReg dst val =>
    { st with pc := st.pc + 1, regs := regWriteFn st.regs dst val }
  | Instr.domRead node dst =>
    { st with pc := st.pc + 1, regs := regWriteFn st.regs dst (st.dom node) }
  | Instr.domWrite node src =>
    { st with pc := st.pc + 1, dom := domWriteFn st.dom node (st.regs src) }
  | Instr.hostCall _ _ _ => { st with trapped := true }
  | Instr.branchIf reg target =>
    if st.regs reg == 0 then
      { st with pc := st.pc + 1 }
    else
      { st with pc := target }
  | Instr.pushCatch hpc =>
    { st with pc := st.pc + 1, frames := Frame.catchHandler hpc :: st.frames }
  | Instr.popCatch =>
    { st with pc := st.pc + 1, frames := popTopCatch st.frames }
  | Instr.throwCatchable =>
    match unwindToCatch st.frames with
    | some (hpc, rest) => { st with pc := hpc, frames := rest }
    | none => { st with trapped := true }
  | Instr.returnFrame =>
    match st.frames with
    | Frame.callRet rpc :: rest => { st with pc := rpc, frames := rest }
    | _ => st
  | Instr.hostTrap _ => { st with trapped := true }
  | Instr.halt => st

def stepLive (P : Program) (capLim maxF : Nat) (O : HostOracle)
    (idx : Nat) (st : HostMachineState) : HostMachineState :=
  if st.trapped then
    st
  else
    match P st.pc with
    | Instr.hostCall capId dst listenerPc =>
      if capId < capLim && st.frames.length < maxF then
        applyHostReply st dst listenerPc (O idx capId st.dom)
      else
        { st with trapped := true }
    | ins => stepGuestNonHost ins st

def runLiveAux (P : Program) (capLim maxF : Nat) (O : HostOracle) :
    Nat -> Nat -> HostMachineState -> HostMachineState
  | 0, _, st => st
  | k + 1, idx, st =>
    runLiveAux P capLim maxF O k (idx + 1) (stepLive P capLim maxF O idx st)

def runLive (P : Program) (capLim maxF : Nat) (O : HostOracle)
    (st : HostMachineState) (n : Nat) : HostMachineState :=
  runLiveAux P capLim maxF O n 0 st

inductive TraceEntry where
  | guestInternal
  | hostEvent (reply : HostReply)
  deriving DecidableEq, Repr

def recordStep (P : Program) (capLim maxF : Nat) (O : HostOracle)
    (idx : Nat) (st : HostMachineState) : Prod TraceEntry HostMachineState :=
  if st.trapped then
    (TraceEntry.guestInternal, st)
  else
    match P st.pc with
    | Instr.hostCall capId dst listenerPc =>
      if capId < capLim && st.frames.length < maxF then
        let reply := O idx capId st.dom
        (TraceEntry.hostEvent reply, applyHostReply st dst listenerPc reply)
      else
        (TraceEntry.guestInternal, { st with trapped := true })
    | ins => (TraceEntry.guestInternal, stepGuestNonHost ins st)

def recordTraceAux (P : Program) (capLim maxF : Nat) (O : HostOracle) :
    Nat -> Nat -> HostMachineState -> List TraceEntry
  | 0, _, _ => []
  | k + 1, idx, st =>
    let res := recordStep P capLim maxF O idx st
    res.1 :: recordTraceAux P capLim maxF O k (idx + 1) res.2

def recordTrace (P : Program) (capLim maxF : Nat) (O : HostOracle)
    (st : HostMachineState) (n : Nat) : List TraceEntry :=
  recordTraceAux P capLim maxF O n 0 st

def reduceTrace : List TraceEntry -> List HostReply
  | [] => []
  | TraceEntry.guestInternal :: rest => reduceTrace rest
  | TraceEntry.hostEvent reply :: rest => reply :: reduceTrace rest

def runReplay (P : Program) (capLim maxF : Nat) :
    Nat -> HostMachineState -> List HostReply -> HostMachineState
  | 0, st, _ => st
  | k + 1, st, trace =>
    if st.trapped then
      runReplay P capLim maxF k st trace
    else
      match P st.pc with
      | Instr.hostCall capId dst listenerPc =>
        if capId < capLim && st.frames.length < maxF then
          match trace with
          | reply :: rest =>
            runReplay P capLim maxF k (applyHostReply st dst listenerPc reply) rest
          | [] => { st with trapped := true }
        else
          runReplay P capLim maxF k { st with trapped := true } trace
      | ins =>
        runReplay P capLim maxF k (stepGuestNonHost ins st) trace

theorem stepLive_trapped_absorbing (P : Program) (capLim maxF idx : Nat)
    (O : HostOracle) (st : HostMachineState) (ht : st.trapped = true) :
    stepLive P capLim maxF O idx st = st := by
  simp [stepLive, ht]

theorem runLive_trapped_absorbing (P : Program) (capLim maxF : Nat)
    (O : HostOracle) (st : HostMachineState) (n : Nat) (ht : st.trapped = true) :
    runLive P capLim maxF O st n = st := by
  unfold runLive
  have haux : forall k idx,
      runLiveAux P capLim maxF O k idx st = st := by
    intro k
    induction k with
    | zero => intro _; rfl
    | succ m ih =>
      intro idx
      unfold runLiveAux
      rw [stepLive_trapped_absorbing P capLim maxF idx O st ht]
      exact ih (idx + 1)
  exact haux n 0

theorem host_trap_absorbing_no_fallthrough (P : Program) (capLim maxF : Nat)
    (O : HostOracle) (st : HostMachineState) (code n : Nat)
    (htrap : P st.pc = Instr.hostTrap code) :
    let fin := runLive P capLim maxF O st (n + 1)
    fin.trapped = true /\ fin.dom = st.dom /\ fin.frames = st.frames := by
  cases hst : st.trapped with
  | true =>
    have hrun := runLive_trapped_absorbing P capLim maxF O st (n + 1) hst
    dsimp
    rw [hrun]
    exact And.intro hst (And.intro rfl rfl)
  | false =>
    have hstep : stepLive P capLim maxF O 0 st = { st with trapped := true } := by
      simp [stepLive, hst, htrap, stepGuestNonHost]
    have hrun : runLive P capLim maxF O st (n + 1) = { st with trapped := true } := by
      unfold runLive runLiveAux
      rw [hstep]
      have haux : forall k idx,
          runLiveAux P capLim maxF O k idx { st with trapped := true } =
            { st with trapped := true } := by
        intro k
        induction k with
        | zero => intro _; rfl
        | succ m ih =>
          intro idx
          unfold runLiveAux
          rw [stepLive_trapped_absorbing P capLim maxF idx O { st with trapped := true } rfl]
          exact ih (idx + 1)
      exact haux n 1
    dsimp
    rw [hrun]
    exact And.intro rfl (And.intro rfl rfl)

theorem throwCatchable_unwinds_to_handler (P : Program) (capLim maxF idx hpc : Nat)
    (O : HostOracle) (st : HostMachineState) (rest : List Frame)
    (hnt : st.trapped = false)
    (hf : st.frames = Frame.catchHandler hpc :: rest)
    (hthr : P st.pc = Instr.throwCatchable) :
    let st' := stepLive P capLim maxF O idx st
    st'.trapped = false /\ st'.pc = hpc /\ st'.frames = rest := by
  simp [stepLive, hnt, hthr, stepGuestNonHost, unwindToCatch, hf]

theorem host_ret_branch_steering (P : Program) (capLim maxF : Nat)
    (st : HostMachineState) (capId dst lpc target v : Nat)
    (O1 O2 : HostOracle)
    (hnt : st.trapped = false)
    (hcap : capId < capLim)
    (hf : st.frames.length < maxF)
    (hc0 : P st.pc = Instr.hostCall capId dst lpc)
    (hc1 : P (st.pc + 1) = Instr.branchIf dst target)
    (hfl1 : (O1 0 capId st.dom).fireListener = false)
    (hfl2 : (O2 0 capId st.dom).fireListener = false)
    (hv1 : (O1 0 capId st.dom).retVal = 0)
    (hv2 : (O2 0 capId st.dom).retVal = v + 1)
    (htarg : Not (target = st.pc + 2)) :
    (runLive P capLim maxF O1 st 2).pc = st.pc + 2 /\
    (runLive P capLim maxF O2 st 2).pc = target /\
    Not ((runLive P capLim maxF O1 st 2).pc =
         (runLive P capLim maxF O2 st 2).pc) := by
  have h1s0 :
      stepLive P capLim maxF O1 0 st =
        { pc := st.pc + 1
        , regs := regWriteFn st.regs dst 0
        , dom := domWriteFn st.dom (O1 0 capId st.dom).mutNode (O1 0 capId st.dom).mutVal
        , frames := st.frames
        , trapped := false } := by
    simp [stepLive, hnt, hc0, hcap, hf, applyHostReply, hfl1, hv1]
  have h2s0 :
      stepLive P capLim maxF O2 0 st =
        { pc := st.pc + 1
        , regs := regWriteFn st.regs dst (v + 1)
        , dom := domWriteFn st.dom (O2 0 capId st.dom).mutNode (O2 0 capId st.dom).mutVal
        , frames := st.frames
        , trapped := false } := by
    simp [stepLive, hnt, hc0, hcap, hf, applyHostReply, hfl2, hv2]
  have hreg0 : regWriteFn st.regs dst 0 dst = 0 := by
    simp [regWriteFn]
  have hreg1 : regWriteFn st.regs dst (v + 1) dst = v + 1 := by
    simp [regWriteFn]
  have hpc1 : (runLive P capLim maxF O1 st 2).pc = st.pc + 2 := by
    unfold runLive runLiveAux
    rw [h1s0]
    unfold runLiveAux
    simp [stepLive, hc1, stepGuestNonHost, hreg0, runLiveAux]
  have hpc2 : (runLive P capLim maxF O2 st 2).pc = target := by
    unfold runLive runLiveAux
    rw [h2s0]
    unfold runLiveAux
    simp [stepLive, hc1, stepGuestNonHost, hreg1, runLiveAux]
  refine And.intro hpc1 (And.intro hpc2 ?_)
  rw [hpc1, hpc2]
  intro h
  exact htarg (Eq.symm h)

theorem reentrant_host_replay_bisim_aux (P : Program) (capLim maxF : Nat)
    (O : HostOracle) (n idx : Nat) (st : HostMachineState) (tail : List HostReply) :
    runReplay P capLim maxF n st
      (reduceTrace (recordTraceAux P capLim maxF O n idx st) ++ tail) =
    runLiveAux P capLim maxF O n idx st := by
  induction n generalizing idx st with
  | zero =>
    rfl
  | succ k ih =>
    unfold recordTraceAux recordStep runReplay runLiveAux stepLive
    cases ht : st.trapped with
    | true =>
      simp [reduceTrace]
      exact ih (idx + 1) st
    | false =>
      simp
      cases hpc : P st.pc with
      | hostCall capId dst listenerPc =>
        dsimp
        split
        { simp [reduceTrace]
          exact ih (idx + 1) (applyHostReply st dst listenerPc (O idx capId st.dom)) }
        { simp [reduceTrace]
          exact ih (idx + 1) { st with trapped := true } }
      | nop =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost Instr.nop st)
      | setReg dst val =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.setReg dst val) st)
      | domRead node dst =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.domRead node dst) st)
      | domWrite node src =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.domWrite node src) st)
      | branchIf reg target =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.branchIf reg target) st)
      | pushCatch hpc_ =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.pushCatch hpc_) st)
      | popCatch =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost Instr.popCatch st)
      | throwCatchable =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost Instr.throwCatchable st)
      | returnFrame =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost Instr.returnFrame st)
      | hostTrap code =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost (Instr.hostTrap code) st)
      | halt =>
        simp [reduceTrace]
        exact ih (idx + 1) (stepGuestNonHost Instr.halt st)

theorem reentrant_host_replay_bisim (P : Program) (capLim maxF : Nat)
    (O : HostOracle) (st : HostMachineState) (n : Nat) :
    runReplay P capLim maxF n st (reduceTrace (recordTrace P capLim maxF O st n)) =
    runLive P capLim maxF O st n := by
  have h := reentrant_host_replay_bisim_aux P capLim maxF O n 0 st []
  rw [List.append_nil] at h
  exact h

def reentrantProg (target : Nat) : Program
  | 0 => Instr.hostCall 0 1 3
  | 1 => Instr.branchIf 1 target
  | 2 => Instr.halt
  | 3 => Instr.setReg 2 77
  | 4 => Instr.domWrite 5 2
  | 5 => Instr.returnFrame
  | 6 => Instr.setReg 3 99
  | 7 => Instr.domWrite 8 3
  | _ => Instr.halt

def zeroState : HostMachineState :=
  { pc := 0, regs := fun _ => 0, dom := fun _ => 0, frames := [], trapped := false }

def reentrantOracle (rv : Nat) : HostOracle
  | 0, 0, _ => { retVal := rv, mutNode := 1, mutVal := 11, fireListener := true }
  | _, _, _ => { retVal := 0, mutNode := 0, mutVal := 0, fireListener := false }

theorem host_ret_branch_steering_witness :
    let prog := reentrantProg 6
    let s1 := runLive prog 4 4 (reentrantOracle 0) zeroState 8
    let s2 := runLive prog 4 4 (reentrantOracle 42) zeroState 8
    s1.pc = 2 /\ s2.pc = 8 /\ s1.dom 8 = 0 /\ s2.dom 8 = 99 /\ Not (s1.pc = s2.pc) := by
  dsimp
  have hs1 :
      runLive (reentrantProg 6) 4 4 (reentrantOracle 0) zeroState 8 =
        { pc := 2
        , regs := regWriteFn (regWriteFn zeroState.regs 1 0) 2 77
        , dom := domWriteFn (domWriteFn zeroState.dom 1 11) 5 77
        , frames := []
        , trapped := false } := by
    simp [runLive, runLiveAux, stepLive, stepGuestNonHost, reentrantProg,
          reentrantOracle, zeroState, applyHostReply, regWriteFn]
  have hs2 :
      runLive (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8 =
        { pc := 8
        , regs := regWriteFn (regWriteFn (regWriteFn zeroState.regs 1 42) 2 77) 3 99
        , dom := domWriteFn (domWriteFn (domWriteFn zeroState.dom 1 11) 5 77) 8 99
        , frames := []
        , trapped := false } := by
    simp [runLive, runLiveAux, stepLive, stepGuestNonHost, reentrantProg,
          reentrantOracle, zeroState, applyHostReply, regWriteFn]
  rw [hs1, hs2]
  simp [domWriteFn, zeroState]

theorem reentrant_callback_executes_listener_and_returns :
    let prog := reentrantProg 6
    let oracle := reentrantOracle 42
    let trace := reduceTrace (recordTrace prog 4 4 oracle zeroState 8)
    let live := runLive prog 4 4 oracle zeroState 8
    let replay := runReplay prog 4 4 8 zeroState trace
    trace.length = 1 /\
    live.pc = 8 /\ live.frames = [] /\ live.trapped = false /\
    live.dom 1 = 11 /\ live.dom 5 = 77 /\ live.dom 8 = 99 /\
    replay = live := by
  dsimp
  have htr :
      (reduceTrace (recordTrace (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8)).length =
      1 := by
    simp [recordTrace, recordTraceAux, recordStep, reduceTrace, stepGuestNonHost,
          reentrantProg, reentrantOracle, zeroState, applyHostReply, regWriteFn]
  have hlive :
      runLive (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8 =
        { pc := 8
        , regs := regWriteFn (regWriteFn (regWriteFn zeroState.regs 1 42) 2 77) 3 99
        , dom := domWriteFn (domWriteFn (domWriteFn zeroState.dom 1 11) 5 77) 8 99
        , frames := []
        , trapped := false } := by
    simp [runLive, runLiveAux, stepLive, stepGuestNonHost, reentrantProg,
          reentrantOracle, zeroState, applyHostReply, regWriteFn]
  have hbis := reentrant_host_replay_bisim (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8
  refine And.intro htr ?_
  rw [hlive]
  refine And.intro rfl (And.intro rfl (And.intro rfl ?_))
  refine And.intro (by simp [domWriteFn]) (And.intro (by simp [domWriteFn])
    (And.intro (by simp [domWriteFn]) ?_))
  rw [<- hlive]
  exact hbis

theorem domWriteFn_commutes_disjoint (dom : DomMem) (na nb va vb : Nat)
    (hne : Not (na = nb)) :
    domWriteFn (domWriteFn dom na va) nb vb =
    domWriteFn (domWriteFn dom nb vb) na va := by
  funext n
  unfold domWriteFn
  by_cases hnb : n = nb
  { subst hnb
    have hba : (n == na) = false := by
      cases h : (n == na) with
      | false => rfl
      | true => exact False.elim (hne (Eq.symm (beq_iff_eq.mp h)))
    simp [hba] }
  { have hnb_b : (n == nb) = false := by
      cases h : (n == nb) with
      | false => rfl
      | true => exact False.elim (hnb (beq_iff_eq.mp h))
    simp [hnb_b] }

theorem domWriteFn_read_disjoint (dom : DomMem) (na nb va : Nat)
    (hne : Not (na = nb)) :
    domWriteFn dom na va nb = dom nb := by
  unfold domWriteFn
  have hba : (nb == na) = false := by
    cases h : (nb == na) with
    | false => rfl
    | true => exact False.elim (hne (Eq.symm (beq_iff_eq.mp h)))
  simp [hba]

theorem commuting_host_read_write_confluence (dom : DomMem)
    (hostNode readNode writeNode hostVal writeVal : Nat)
    (hneRead : Not (hostNode = readNode))
    (hneWrite : Not (hostNode = writeNode)) :
    let afterHost := domWriteFn dom hostNode hostVal
    let readDuringListener := afterHost readNode
    let afterListener := domWriteFn afterHost writeNode writeVal
    let swapped := domWriteFn (domWriteFn dom writeNode writeVal) hostNode hostVal
    readDuringListener = dom readNode /\ afterListener = swapped := by
  exact And.intro
    (domWriteFn_read_disjoint dom hostNode readNode hostVal hneRead)
    (domWriteFn_commutes_disjoint dom hostNode writeNode hostVal writeVal hneWrite)

-- Paired negative knockouts for Family 11:
-- (a) Dropping hostRet during replay breaks bisimulation.
-- (b) Allowing hostTrap fallthrough into catchHandler breaks DOM preservation.
-- (c) Out-of-bounds capability dispatch breaks capability-table safety.

def applyHostReplyDropRet (st : HostMachineState) (listenerPc : Nat)
    (reply : HostReply) : HostMachineState :=
  let dom' := domWriteFn st.dom reply.mutNode reply.mutVal
  if reply.fireListener then
    { pc := listenerPc
    , regs := st.regs
    , dom := dom'
    , frames := Frame.callRet (st.pc + 1) :: st.frames
    , trapped := false }
  else
    { pc := st.pc + 1
    , regs := st.regs
    , dom := dom'
    , frames := st.frames
    , trapped := false }

def replayDropHostRet (P : Program) (capLim maxF : Nat) :
    Nat -> HostMachineState -> List HostReply -> HostMachineState
  | 0, st, _ => st
  | k + 1, st, trace =>
    if st.trapped then
      replayDropHostRet P capLim maxF k st trace
    else
      match P st.pc with
      | Instr.hostCall capId _ listenerPc =>
        if capId < capLim && st.frames.length < maxF then
          match trace with
          | reply :: rest =>
            replayDropHostRet P capLim maxF k (applyHostReplyDropRet st listenerPc reply) rest
          | [] => { st with trapped := true }
        else
          replayDropHostRet P capLim maxF k { st with trapped := true } trace
      | ins =>
        replayDropHostRet P capLim maxF k (stepGuestNonHost ins st) trace

theorem dropped_host_ret_breaks_replay_bisim :
    let prog := reentrantProg 6
    let oracle := reentrantOracle 42
    let trace := reduceTrace (recordTrace prog 4 4 oracle zeroState 8)
    let live := runLive prog 4 4 oracle zeroState 8
    let badReplay := replayDropHostRet prog 4 4 8 zeroState trace
    live.pc = 8 /\ live.dom 8 = 99 /\
    badReplay.pc = 2 /\ badReplay.dom 8 = 0 /\
    Not (badReplay.pc = live.pc) /\ Not (badReplay.dom 8 = live.dom 8) := by
  dsimp
  have hlive :
      runLive (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8 =
        { pc := 8
        , regs := regWriteFn (regWriteFn (regWriteFn zeroState.regs 1 42) 2 77) 3 99
        , dom := domWriteFn (domWriteFn (domWriteFn zeroState.dom 1 11) 5 77) 8 99
        , frames := []
        , trapped := false } := by
    simp [runLive, runLiveAux, stepLive, stepGuestNonHost, reentrantProg,
          reentrantOracle, zeroState, applyHostReply, regWriteFn]
  have hbad :
      replayDropHostRet (reentrantProg 6) 4 4 8 zeroState
        (reduceTrace (recordTrace (reentrantProg 6) 4 4 (reentrantOracle 42) zeroState 8)) =
        { pc := 2
        , regs := regWriteFn zeroState.regs 2 77
        , dom := domWriteFn (domWriteFn zeroState.dom 1 11) 5 77
        , frames := []
        , trapped := false } := by
    simp [recordTrace, recordTraceAux, recordStep, reduceTrace, replayDropHostRet,
          stepGuestNonHost, reentrantProg, reentrantOracle, zeroState,
          applyHostReply, applyHostReplyDropRet, regWriteFn]
  rw [hlive, hbad]
  simp [domWriteFn, zeroState]

def stepWithTrapFallthrough (P : Program) (capLim maxF idx : Nat)
    (O : HostOracle) (st : HostMachineState) : HostMachineState :=
  if st.trapped then
    st
  else
    match P st.pc with
    | Instr.hostTrap _ =>
      match unwindToCatch st.frames with
      | some (hpc, rest) => { st with pc := hpc, frames := rest }
      | none => { st with trapped := true }
    | _ => stepLive P capLim maxF O idx st

def runWithTrapFallthrough (P : Program) (capLim maxF : Nat) (O : HostOracle) :
    Nat -> Nat -> HostMachineState -> HostMachineState
  | 0, _, st => st
  | k + 1, idx, st =>
    runWithTrapFallthrough P capLim maxF O k (idx + 1)
      (stepWithTrapFallthrough P capLim maxF idx O st)

def trapTestProg : Program
  | 0 => Instr.pushCatch 3
  | 1 => Instr.hostTrap 7
  | 2 => Instr.halt
  | 3 => Instr.setReg 1 55
  | 4 => Instr.domWrite 9 1
  | _ => Instr.halt

theorem trap_fallthrough_breaks_dom_preservation :
    let oracle : HostOracle := fun _ _ _ =>
      { retVal := 0, mutNode := 0, mutVal := 0, fireListener := false }
    let good := runLive trapTestProg 4 4 oracle zeroState 5
    let bad := runWithTrapFallthrough trapTestProg 4 4 oracle 5 0 zeroState
    good.trapped = true /\ good.dom 9 = 0 /\
    bad.trapped = false /\ bad.dom 9 = 55 /\
    Not (bad.dom 9 = good.dom 9) := by
  dsimp
  have hgood :
      runLive trapTestProg 4 4 (fun _ _ _ =>
        { retVal := 0, mutNode := 0, mutVal := 0, fireListener := false }) zeroState 5 =
        { pc := 1
        , regs := zeroState.regs
        , dom := zeroState.dom
        , frames := [Frame.catchHandler 3]
        , trapped := true } := by
    simp [runLive, runLiveAux, stepLive, stepGuestNonHost, trapTestProg, zeroState]
  have hbad :
      runWithTrapFallthrough trapTestProg 4 4 (fun _ _ _ =>
        { retVal := 0, mutNode := 0, mutVal := 0, fireListener := false }) 5 0 zeroState =
        { pc := 5
        , regs := regWriteFn zeroState.regs 1 55
        , dom := domWriteFn zeroState.dom 9 55
        , frames := []
        , trapped := false } := by
    simp [runWithTrapFallthrough, stepWithTrapFallthrough, stepLive, stepGuestNonHost,
          unwindToCatch, trapTestProg, zeroState, regWriteFn]
  rw [hgood, hbad]
  simp [domWriteFn, zeroState]

def stepUncheckedCap (P : Program) (maxF idx : Nat) (O : HostOracle)
    (st : HostMachineState) : HostMachineState :=
  if st.trapped then
    st
  else
    match P st.pc with
    | Instr.hostCall capId dst listenerPc =>
      if st.frames.length < maxF then
        applyHostReply st dst listenerPc (O idx capId st.dom)
      else
        { st with trapped := true }
    | ins => stepGuestNonHost ins st

def oobCapProg : Program
  | 0 => Instr.hostCall 99 1 0
  | _ => Instr.halt

theorem oob_cap_dispatch_breaks_safety :
    let oracle : HostOracle := fun _ _ _ =>
      { retVal := 1, mutNode := 4, mutVal := 88, fireListener := false }
    let good := stepLive oobCapProg 4 4 oracle 0 zeroState
    let bad := stepUncheckedCap oobCapProg 4 0 oracle zeroState
    good.trapped = true /\ good.dom 4 = 0 /\
    bad.trapped = false /\ bad.dom 4 = 88 /\
    Not (bad.dom 4 = good.dom 4) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl (And.intro rfl ?_)))
  intro h
  cases h

-- ============================================================================
-- 12. Declarative WebIDL DAG Acyclicity, [Reflect] Content-Attribute Lens Laws,
--     Disjoint Attribute/Element Commutativity & Primordial Isolation
-- ============================================================================

abbrev IfaceId := Nat
abbrev ParentMap := IfaceId -> Option IfaceId
abbrev RankMap := IfaceId -> Nat

def RankDecreases (parentOf : ParentMap) (rank : RankMap) : Prop :=
  forall i p, parentOf i = some p -> rank p < rank i

def walkAncestors (parentOf : ParentMap) : Nat -> IfaceId -> Option IfaceId
  | 0, i => parentOf i
  | k + 1, i =>
    match parentOf i with
    | none => none
    | some p => walkAncestors parentOf k p

theorem webidl_dag_walk_terminates_ge (parentOf : ParentMap) (rank : RankMap)
    (hdec : RankDecreases parentOf rank) :
    forall steps i, rank i <= steps -> walkAncestors parentOf steps i = none := by
  intro steps
  induction steps with
  | zero =>
    intro i hle
    unfold walkAncestors
    cases hp : parentOf i with
    | none => rfl
    | some p =>
      have hlt : rank p < rank i := hdec i p hp
      have hzero : rank i = 0 := Nat.eq_zero_of_le_zero hle
      rw [hzero] at hlt
      exact False.elim (Nat.not_lt_zero (rank p) hlt)
  | succ k ih =>
    intro i hle
    unfold walkAncestors
    cases hp : parentOf i with
    | none => rfl
    | some p =>
      have hlt : rank p < rank i := hdec i p hp
      have hle' : rank p <= k := Nat.le_of_lt_succ (Nat.lt_of_lt_of_le hlt hle)
      exact ih p hle'

theorem webidl_dag_walk_terminates (parentOf : ParentMap) (rank : RankMap)
    (hdec : RankDecreases parentOf rank) (i : IfaceId) :
    walkAncestors parentOf (rank i) i = none :=
  webidl_dag_walk_terminates_ge parentOf rank hdec (rank i) i (Nat.le_refl (rank i))

inductive ReflectKind where
  | rString
  | rBool
  | rLong
  deriving DecidableEq, Repr

abbrev ElemId := Nat
abbrev AttrId := Nat
abbrev AttrStore := ElemId -> AttrId -> Option Nat

def setAttrRaw (s : AttrStore) (e : ElemId) (a : AttrId) (v : Option Nat) : AttrStore :=
  fun e' a' => if e' == e && a' == a then v else s e' a'

def encodeReflect : ReflectKind -> Nat -> Option Nat
  | ReflectKind.rString, v => some v
  | ReflectKind.rBool, b => if b == 0 then none else some 0
  | ReflectKind.rLong, v => some v

def reflectSet (k : ReflectKind) (s : AttrStore) (e : ElemId) (a : AttrId)
    (v : Nat) : AttrStore :=
  setAttrRaw s e a (encodeReflect k v)

def reflectSetString (s : AttrStore) (e : ElemId) (a : AttrId) (v : Nat) : AttrStore :=
  reflectSet ReflectKind.rString s e a v

def reflectSetBool (s : AttrStore) (e : ElemId) (a : AttrId) (b : Bool) : AttrStore :=
  reflectSet ReflectKind.rBool s e a (if b then 1 else 0)

def reflectSetLong (s : AttrStore) (e : ElemId) (a : AttrId) (v : Nat) : AttrStore :=
  reflectSet ReflectKind.rLong s e a v

def reflectGetString (s : AttrStore) (e : ElemId) (a : AttrId) (dflt : Nat) : Nat :=
  match s e a with
  | some v => v
  | none => dflt

def reflectGetBool (s : AttrStore) (e : ElemId) (a : AttrId) : Bool :=
  match s e a with
  | some _ => true
  | none => false

def reflectGetLong (s : AttrStore) (e : ElemId) (a : AttrId) (dflt : Nat) : Nat :=
  match s e a with
  | some v => v
  | none => dflt

theorem webidl_reflect_string_put_get (s : AttrStore) (e : ElemId) (a : AttrId)
    (v dflt : Nat) :
    reflectGetString (reflectSetString s e a v) e a dflt = v := by
  simp [reflectGetString, reflectSetString, reflectSet, setAttrRaw, encodeReflect]

theorem webidl_reflect_string_put_put (s : AttrStore) (e : ElemId) (a : AttrId)
    (v1 v2 : Nat) :
    reflectSetString (reflectSetString s e a v1) e a v2 = reflectSetString s e a v2 := by
  funext e' a'
  unfold reflectSetString reflectSet setAttrRaw encodeReflect
  by_cases h : (e' == e && a' == a)
  { simp [h] }
  { simp [h] }

theorem webidl_reflect_bool_put_get (s : AttrStore) (e : ElemId) (a : AttrId) (b : Bool) :
    reflectGetBool (reflectSetBool s e a b) e a = b := by
  cases b <;>
    simp [reflectGetBool, reflectSetBool, reflectSet, setAttrRaw, encodeReflect]

theorem webidl_reflect_bool_remove_false (s : AttrStore) (e : ElemId) (a : AttrId) :
    (reflectSetBool s e a false) e a = none /\
    reflectSetBool (reflectSetBool s e a false) e a false = reflectSetBool s e a false /\
    reflectSetBool (reflectSetBool s e a true) e a false = reflectSetBool s e a false := by
  refine And.intro ?_ (And.intro ?_ ?_)
  { simp [reflectSetBool, reflectSet, setAttrRaw, encodeReflect] }
  { funext e' a'
    unfold reflectSetBool reflectSet setAttrRaw encodeReflect
    by_cases h : (e' == e && a' == a) <;> simp [h] }
  { funext e' a'
    unfold reflectSetBool reflectSet setAttrRaw encodeReflect
    by_cases h : (e' == e && a' == a) <;> simp [h] }

theorem webidl_reflect_long_put_get (s : AttrStore) (e : ElemId) (a : AttrId)
    (v dflt : Nat) :
    reflectGetLong (reflectSetLong s e a v) e a dflt = v := by
  simp [reflectGetLong, reflectSetLong, reflectSet, setAttrRaw, encodeReflect]

theorem webidl_reflect_long_put_put (s : AttrStore) (e : ElemId) (a : AttrId)
    (v1 v2 : Nat) :
    reflectSetLong (reflectSetLong s e a v1) e a v2 = reflectSetLong s e a v2 := by
  funext e' a'
  unfold reflectSetLong reflectSet setAttrRaw encodeReflect
  by_cases h : (e' == e && a' == a) <;> simp [h]

theorem webidl_reflect_disjoint_attr_commutes (s : AttrStore) (e : ElemId)
    (a1 a2 : AttrId) (k1 k2 : ReflectKind) (v1 v2 : Nat)
    (hne : Not (a1 = a2)) :
    reflectSet k2 (reflectSet k1 s e a1 v1) e a2 v2 =
    reflectSet k1 (reflectSet k2 s e a2 v2) e a1 v1 := by
  funext e' a'
  unfold reflectSet setAttrRaw
  by_cases he : e' = e
  { subst he
    by_cases ha1 : a' = a1
    { subst ha1
      have h12 : (a' == a2) = false := by
        cases h : (a' == a2) with
        | false => rfl
        | true => exact False.elim (hne (beq_iff_eq.mp h))
      simp [h12] }
    { have ha1f : (a' == a1) = false := by
        cases h : (a' == a1) with
        | false => rfl
        | true => exact False.elim (ha1 (beq_iff_eq.mp h))
      simp [ha1f] } }
  { have hef : (e' == e) = false := by
      cases h : (e' == e) with
      | false => rfl
      | true => exact False.elim (he (beq_iff_eq.mp h))
    simp [hef] }

theorem webidl_reflect_disjoint_elem_commutes (s : AttrStore) (e1 e2 : ElemId)
    (a1 a2 : AttrId) (k1 k2 : ReflectKind) (v1 v2 : Nat)
    (hne : Not (e1 = e2)) :
    reflectSet k2 (reflectSet k1 s e1 a1 v1) e2 a2 v2 =
    reflectSet k1 (reflectSet k2 s e2 a2 v2) e1 a1 v1 := by
  funext e' a'
  unfold reflectSet setAttrRaw
  by_cases he1 : e' = e1
  { subst he1
    have h12 : (e' == e2) = false := by
      cases h : (e' == e2) with
      | false => rfl
      | true => exact False.elim (hne (beq_iff_eq.mp h))
    simp [h12] }
  { have he1f : (e' == e1) = false := by
      cases h : (e' == e1) with
      | false => rfl
      | true => exact False.elim (he1 (beq_iff_eq.mp h))
    simp [he1f] }

theorem webidl_reflect_disjoint_attr_read_invariant (s : AttrStore) (e : ElemId)
    (a1 a2 : AttrId) (k : ReflectKind) (v : Nat) (hne : Not (a1 = a2)) :
    (reflectSet k s e a1 v) e a2 = s e a2 := by
  unfold reflectSet setAttrRaw
  have h21 : (a2 == a1) = false := by
    cases h : (a2 == a1) with
    | false => rfl
    | true => exact False.elim (hne (Eq.symm (beq_iff_eq.mp h)))
  simp [h21]

theorem webidl_reflect_disjoint_elem_read_invariant (s : AttrStore) (e1 e2 : ElemId)
    (a1 a2 : AttrId) (k : ReflectKind) (v : Nat) (hne : Not (e1 = e2)) :
    (reflectSet k s e1 a1 v) e2 a2 = s e2 a2 := by
  unfold reflectSet setAttrRaw
  have h21 : (e2 == e1) = false := by
    cases h : (e2 == e1) with
    | false => rfl
    | true => exact False.elim (hne (Eq.symm (beq_iff_eq.mp h)))
  simp [h21]

structure WebIdlDesc where
  targetProto : ObjId
  propName : Key
  descVal : Val
  isConst : Bool
  deriving DecidableEq, Repr

def installWebIdlDesc (st : HeapState) (d : WebIdlDesc) : GuardResult HeapState :=
  writeProp st d.targetProto d.propName d.descVal

def installWebIdlDescs (st : HeapState) : List WebIdlDesc -> HeapState
  | [] => st
  | d :: rest =>
    match installWebIdlDesc st d with
    | GuardResult.ok st' => installWebIdlDescs st' rest
    | GuardResult.prototypePollutionBlocked => installWebIdlDescs st rest

theorem webidl_install_preserves_primordials (st : HeapState) (descs : List WebIdlDesc) :
    PrimordialsPreserved st (installWebIdlDescs st descs) := by
  induction descs generalizing st with
  | nil =>
    exact And.intro rfl (fun _ _ _ => rfl)
  | cons d rest ih =>
    unfold installWebIdlDescs installWebIdlDesc
    cases hs : writeProp st d.targetProto d.propName d.descVal with
    | prototypePollutionBlocked =>
      exact ih st
    | ok st1 =>
      have h1 := writeProp_ok_preserves_primordials st st1 d.targetProto d.propName d.descVal hs
      have h2 := ih st1
      refine And.intro (Eq.trans h2.1 h1.1) ?_
      intro o k hp
      have hp1 : st1.isPrimordial o = true := by
        rw [h1.1]
        exact hp
      exact Eq.trans (h2.2 o k hp1) (h1.2 o k hp)

structure WebIdlEnv where
  parentOf : ParentMap
  ifaceConsts : IfaceId -> Key -> Option Val
  attrs : AttrStore

def lookupWebIdlConst (env : WebIdlEnv) : Nat -> IfaceId -> Key -> Option Val
  | 0, i, k => env.ifaceConsts i k
  | fuel + 1, i, k =>
    match env.ifaceConsts i k with
    | some v => some v
    | none =>
      match env.parentOf i with
      | some p => lookupWebIdlConst env fuel p k
      | none => none

inductive AttrOp where
  | write (e : ElemId) (a : AttrId) (kind : ReflectKind) (v : Nat)
  deriving DecidableEq, Repr

def applyAttrOp (env : WebIdlEnv) : AttrOp -> WebIdlEnv
  | AttrOp.write e a kind v => { env with attrs := reflectSet kind env.attrs e a v }

def applyAttrOps (env : WebIdlEnv) : List AttrOp -> WebIdlEnv
  | [] => env
  | op :: rest => applyAttrOps (applyAttrOp env op) rest

theorem webidl_constant_immutable_lookup (env : WebIdlEnv)
    (ops : List AttrOp) (fuel : Nat) (i : IfaceId) (k : Key) :
    lookupWebIdlConst (applyAttrOps env ops) fuel i k =
    lookupWebIdlConst env fuel i k := by
  induction ops generalizing env fuel i with
  | nil => rfl
  | cons op rest ih =>
    cases op with
    | write e a kind v =>
      have hstep :
          forall f j,
            lookupWebIdlConst { env with attrs := reflectSet kind env.attrs e a v } f j k =
            lookupWebIdlConst env f j k := by
        intro f
        induction f with
        | zero => intro j; rfl
        | succ m ihm =>
          intro j
          unfold lookupWebIdlConst
          dsimp
          cases env.ifaceConsts j k with
          | some val => rfl
          | none =>
            cases env.parentOf j with
            | none => rfl
            | some p => exact ihm p
      calc
        lookupWebIdlConst
            (applyAttrOps { env with attrs := reflectSet kind env.attrs e a v } rest)
            fuel i k
          = lookupWebIdlConst { env with attrs := reflectSet kind env.attrs e a v }
              fuel i k :=
            ih { env with attrs := reflectSet kind env.attrs e a v } fuel i
        _ = lookupWebIdlConst env fuel i k := hstep fuel i

-- Paired negative knockouts for Family 12:
-- (1) Cyclic WebIDL inheritance breaks strict rank descent and never terminates.
-- (2) Broken boolean reflection storing a value on false fails PutGet soundness.
-- (3) Installing a WebIDL descriptor directly onto a PrimordialCore target breaks isolation.

theorem walkAncestors_cycle_invariant (parentOf : ParentMap) (a b : IfaceId)
    (hab : parentOf a = some b) (hba : parentOf b = some a) :
    forall k,
      walkAncestors parentOf k a = some a \/ walkAncestors parentOf k a = some b := by
  intro k
  induction k generalizing a b with
  | zero =>
    exact Or.inr hab
  | succ m ih =>
    unfold walkAncestors
    rw [hab]
    have hswap := ih b a hba hab
    cases hswap with
    | inl hb => exact Or.inr hb
    | inr ha => exact Or.inl ha

theorem cyclic_webidl_parent_breaks_rank (parentOf : ParentMap) (a b : IfaceId)
    (hab : parentOf a = some b) (hba : parentOf b = some a) :
    (forall rank : RankMap, Not (RankDecreases parentOf rank)) /\
    (forall k : Nat, Not (walkAncestors parentOf k a = none)) := by
  refine And.intro ?_ ?_
  { intro rank hdec
    have h1 : rank b < rank a := hdec a b hab
    have h2 : rank a < rank b := hdec b a hba
    exact Nat.lt_irrefl (rank a) (Nat.lt_trans h2 h1) }
  { intro k hnone
    have hinv := walkAncestors_cycle_invariant parentOf a b hab hba k
    cases hinv with
    | inl ha =>
      rw [ha] at hnone
      cases hnone
    | inr hb =>
      rw [hb] at hnone
      cases hnone }

def brokenSetBool (s : AttrStore) (e : ElemId) (a : AttrId) (_b : Bool) : AttrStore :=
  setAttrRaw s e a (some 0)

theorem broken_bool_reflect_leaves_attr_on_false (s : AttrStore) (e : ElemId) (a : AttrId) :
    (reflectSetBool s e a false) e a = none /\
    reflectGetBool (reflectSetBool s e a false) e a = false /\
    (brokenSetBool s e a false) e a = some 0 /\
    reflectGetBool (brokenSetBool s e a false) e a = true /\
    Not (reflectGetBool (brokenSetBool s e a false) e a = false) := by
  refine And.intro ?_ (And.intro ?_ (And.intro ?_ (And.intro ?_ ?_)))
  { simp [reflectSetBool, reflectSet, setAttrRaw, encodeReflect] }
  { simp [reflectGetBool, reflectSetBool, reflectSet, setAttrRaw, encodeReflect] }
  { simp [brokenSetBool, setAttrRaw] }
  { simp [reflectGetBool, brokenSetBool, setAttrRaw] }
  { intro h
    simp [reflectGetBool, brokenSetBool, setAttrRaw] at h }

def unguardedInstallWebIdlDesc (st : HeapState) (d : WebIdlDesc) : GuardResult HeapState :=
  unguardedWriteProp st d.targetProto d.propName d.descVal

theorem installing_webidl_on_primordial_breaks_isolation :
    let st0 : HeapState :=
      { isPrimordial := fun o => o == 0, props := fun _ _ => none }
    let desc : WebIdlDesc :=
      { targetProto := 0, propName := "id", descVal := 77, isConst := false }
    st0.isPrimordial 0 = true /\
    installWebIdlDesc st0 desc = GuardResult.prototypePollutionBlocked /\
    exists st1,
      unguardedInstallWebIdlDesc st0 desc = GuardResult.ok st1 /\
      Not (PrimordialsPreserved st0 st1) := by
  refine And.intro rfl (And.intro rfl ?_)
  refine Exists.intro
    { isPrimordial := fun o => o == 0
    , props := fun o' k' => if o' == 0 && k' == "id" then some 77 else none }
    (And.intro rfl ?_)
  intro hpres
  have h0 := hpres.2 0 "id" rfl
  simp at h0

-- ============================================================================
-- 13. WHATWG Entity Prefix-Trie Longest-Match Determinism, WebIDL Non-Node
--     Receiver Brand Safety, and Arity/Coercion Primordial Preservation
-- ============================================================================

-- (a) Finite longest-match WHATWG entity prefix-trie lookup & passthrough

inductive EntityTrie where
  | node (val : Option Nat) (edges : List (Prod Nat EntityTrie))
  deriving Repr

def lookupEdge (b : Nat) : List (Prod Nat EntityTrie) -> Option EntityTrie
  | [] => none
  | (k, child) :: rest => if k == b then some child else lookupEdge b rest

def trieTerminal : EntityTrie -> Option Nat
  | EntityTrie.node v _ => v

def trieEdges : EntityTrie -> List (Prod Nat EntityTrie)
  | EntityTrie.node _ es => es

def walkTrieNode (t : EntityTrie) : List Nat -> Option EntityTrie
  | [] => some t
  | b :: rest =>
    match lookupEdge b (trieEdges t) with
    | some child => walkTrieNode child rest
    | none => none

def walkTriePrefix (t : EntityTrie) (bs : List Nat) : Option Nat :=
  match walkTrieNode t bs with
  | some node => trieTerminal node
  | none => none

theorem walkTrieNode_append (t : EntityTrie) (a b : List Nat) :
    walkTrieNode t (a ++ b) =
      match walkTrieNode t a with
      | some u => walkTrieNode u b
      | none => none := by
  induction a generalizing t with
  | nil => simp [walkTrieNode]
  | cons x xs ih =>
    change
      (match lookupEdge x (trieEdges t) with
       | some child => walkTrieNode child (xs ++ b)
       | none => none) =
      match
        (match lookupEdge x (trieEdges t) with
         | some child => walkTrieNode child xs
         | none => none) with
      | some u => walkTrieNode u b
      | none => none
    cases lookupEdge x (trieEdges t) with
    | none => rfl
    | some child => exact ih child

def longestMatchAux (t : EntityTrie) (best : Option (Prod Nat Nat)) (depth : Nat) :
    List Nat -> Option (Prod Nat Nat)
  | [] =>
    match trieTerminal t with
    | some v => some (depth, v)
    | none => best
  | b :: rest =>
    let best' :=
      match trieTerminal t with
      | some v => some (depth, v)
      | none => best
    match lookupEdge b (trieEdges t) with
    | some child => longestMatchAux child best' (depth + 1) rest
    | none => best'

def longestMatch (t : EntityTrie) (bs : List Nat) : Option (Prod Nat Nat) :=
  longestMatchAux t none 0 bs

def firstMatchAux (t : EntityTrie) (depth : Nat) : List Nat -> Option (Prod Nat Nat)
  | [] =>
    match trieTerminal t with
    | some v => some (depth, v)
    | none => none
  | b :: rest =>
    match trieTerminal t with
    | some v => some (depth, v)
    | none =>
      match lookupEdge b (trieEdges t) with
      | some child => firstMatchAux child (depth + 1) rest
      | none => none

def firstMatch (t : EntityTrie) (bs : List Nat) : Option (Prod Nat Nat) :=
  firstMatchAux t 0 bs

def decodeEntitiesAux (t : EntityTrie) : Nat -> List Nat -> List Nat
  | _, [] => []
  | skip + 1, _ :: rest => decodeEntitiesAux t skip rest
  | 0, b :: rest =>
    if b == 38 then
      match longestMatch t rest with
      | some (0, _) => b :: decodeEntitiesAux t 0 rest
      | some (k + 1, cp) => cp :: decodeEntitiesAux t (k + 1) rest
      | none => b :: decodeEntitiesAux t 0 rest
    else
      b :: decodeEntitiesAux t 0 rest

def decodeEntities (t : EntityTrie) (bs : List Nat) : List Nat :=
  decodeEntitiesAux t 0 bs

def NoTrieHit (t : EntityTrie) : List Nat -> Prop
  | [] => True
  | b :: rest =>
    (b = 38 -> longestMatch t rest = none) /\ NoTrieHit t rest

theorem longestMatchAux_mono (t : EntityTrie) (k0 v0 d : Nat) (bs : List Nat) :
    k0 <= d ->
    exists k1 v1,
      longestMatchAux t (some (k0, v0)) d bs = some (k1, v1) /\ k0 <= k1 := by
  intro hk0
  induction bs generalizing t k0 v0 d with
  | nil =>
    unfold longestMatchAux
    cases trieTerminal t with
    | none => exact Exists.intro k0 (Exists.intro v0 (And.intro rfl (Nat.le_refl k0)))
    | some v => exact Exists.intro d (Exists.intro v (And.intro rfl hk0))
  | cons b rest ih =>
    unfold longestMatchAux
    dsimp
    cases ht : trieTerminal t with
    | none =>
      dsimp
      cases hl : lookupEdge b (trieEdges t) with
      | none => exact Exists.intro k0 (Exists.intro v0 (And.intro rfl (Nat.le_refl k0)))
      | some child =>
        exact ih child k0 v0 (d + 1) (Nat.le_trans hk0 (Nat.le_succ d))
    | some v =>
      dsimp
      cases hl : lookupEdge b (trieEdges t) with
      | none => exact Exists.intro d (Exists.intro v (And.intro rfl hk0))
      | some child =>
        have hres := ih child d v (d + 1) (Nat.le_succ d)
        cases hres with
        | intro k1 hrest =>
          cases hrest with
          | intro v1 hp =>
            exact Exists.intro k1 (Exists.intro v1 (And.intro hp.1 (Nat.le_trans hk0 hp.2)))

theorem longestMatchAux_prefix_ge (t : EntityTrie) (best : Option (Prod Nat Nat)) (d : Nat)
    (p suffix : List Nat) (vp : Nat)
    (hp : walkTriePrefix t p = some vp) :
    exists k v,
      longestMatchAux t best d (p ++ suffix) = some (k, v) /\ d + p.length <= k := by
  induction p generalizing t best d with
  | nil =>
    simp [walkTriePrefix, walkTrieNode] at hp
    cases suffix with
    | nil =>
      simp [longestMatchAux, hp]
    | cons b rest =>
      unfold longestMatchAux
      simp [hp]
      cases hl : lookupEdge b (trieEdges t) with
      | none =>
        simp
      | some child =>
        have hm := longestMatchAux_mono child d vp (d + 1) rest (Nat.le_succ d)
        cases hm with
        | intro k1 hrest =>
          cases hrest with
          | intro v1 hv1 =>
            change Exists (fun k =>
              (Exists (fun v =>
                longestMatchAux child (some (d, vp)) (d + 1) rest = some (k, v))) /\ d <= k)
            exact Exists.intro k1 (And.intro (Exists.intro v1 hv1.1) hv1.2)
  | cons b p' ih =>
    simp [walkTriePrefix, walkTrieNode] at hp
    cases hl : lookupEdge b (trieEdges t) with
    | none =>
      rw [hl] at hp
      cases hp
    | some child =>
      rw [hl] at hp
      unfold longestMatchAux
      dsimp
      rw [hl]
      dsimp
      have hp' : walkTriePrefix child p' = some vp := by
        simpa [walkTriePrefix] using hp
      have hsub := ih child (match trieTerminal t with | some v => some (d, v) | none => best)
        (d + 1) hp'
      cases hsub with
      | intro k hrest =>
        cases hrest with
        | intro v hv =>
          refine Exists.intro k (Exists.intro v (And.intro hv.1 ?_))
          omega

theorem longestMatchAux_sound (t root : EntityTrie)
    (prefixAcc : List Nat) (best : Option (Prod Nat Nat)) (bs : List Nat)
    (k v : Nat)
    (hnode : walkTrieNode root prefixAcc = some t)
    (hbest : forall kb vb, best = some (kb, vb) ->
      kb <= prefixAcc.length /\
      exists pb, pb.length = kb /\ walkTriePrefix root pb = some vb /\
        (prefixAcc ++ bs).take kb = pb)
    (hres : longestMatchAux t best prefixAcc.length bs = some (k, v)) :
    k <= prefixAcc.length + bs.length /\
    exists pk, pk.length = k /\ walkTriePrefix root pk = some v /\
      (prefixAcc ++ bs).take k = pk := by
  induction bs generalizing t prefixAcc best with
  | nil =>
    unfold longestMatchAux at hres
    cases ht : trieTerminal t with
    | some vt =>
      rw [ht] at hres
      cases hres
      have hterm : walkTriePrefix root prefixAcc = some v := by
        simp [walkTriePrefix, hnode, ht]
      refine And.intro (Nat.le_refl prefixAcc.length) ?_
      refine Exists.intro prefixAcc (And.intro rfl (And.intro hterm ?_))
      simp
    | none =>
      rw [ht] at hres
      exact hbest k v hres
  | cons b rest ih =>
    unfold longestMatchAux at hres
    dsimp at hres
    let best' :=
      match trieTerminal t with
      | some vt => some (prefixAcc.length, vt)
      | none => best
    have hbest' : forall kb vb, best' = some (kb, vb) ->
        kb <= (prefixAcc ++ [b]).length /\
        exists pb, pb.length = kb /\ walkTriePrefix root pb = some vb /\
          ((prefixAcc ++ [b]) ++ rest).take kb = pb := by
      intro kb vb hbe
      cases ht : trieTerminal t with
      | some vt =>
        dsimp [best'] at hbe
        rw [ht] at hbe
        cases hbe
        have hterm : walkTriePrefix root prefixAcc = some vb := by
          simp [walkTriePrefix, hnode, ht]
        refine And.intro (by simp [List.length_append]) ?_
        refine Exists.intro prefixAcc (And.intro rfl (And.intro hterm ?_))
        rw [List.append_assoc]
        simp
      | none =>
        dsimp [best'] at hbe
        rw [ht] at hbe
        have hb := hbest kb vb hbe
        refine And.intro (Nat.le_trans hb.1 (by simp [List.length_append])) ?_
        cases hb.2 with
        | intro pb hpb =>
          refine Exists.intro pb (And.intro hpb.1 (And.intro hpb.2.1 ?_))
          rw [List.append_assoc, List.cons_append, List.nil_append]
          exact hpb.2.2
    cases hl : lookupEdge b (trieEdges t) with
    | none =>
      rw [hl] at hres
      dsimp at hres
      have hb := hbest' k v hres
      refine And.intro (by
        have hlen : (prefixAcc ++ [b]).length = prefixAcc.length + 1 := by
          simp [List.length_append]
        have h1 := hb.1
        rw [hlen] at h1
        have hle : prefixAcc.length + 1 <= prefixAcc.length + (b :: rest).length := by
          simp only [List.length_cons]
          omega
        exact Nat.le_trans h1 hle) ?_
      cases hb.2 with
      | intro pb hpb =>
        refine Exists.intro pb (And.intro hpb.1 (And.intro hpb.2.1 ?_))
        rw [List.append_assoc, List.cons_append, List.nil_append] at hpb
        exact hpb.2.2
    | some child =>
      rw [hl] at hres
      dsimp at hres
      have hlen_step : prefixAcc.length + 1 = (prefixAcc ++ [b]).length := by
        simp [List.length_append]
      rw [hlen_step] at hres
      have hnode_child : walkTrieNode root (prefixAcc ++ [b]) = some child := by
        rw [walkTrieNode_append, hnode]
        simp [walkTrieNode, hl]
      have hcall := ih child (prefixAcc ++ [b]) best' hnode_child hbest' hres
      refine And.intro ?_ ?_
      { have h1 := hcall.1
        simp only [List.length_append, List.length_cons, List.length_nil] at h1
        simp only [List.length_cons]
        omega }
      { cases hcall.2 with
        | intro pk hpk =>
          refine Exists.intro pk (And.intro hpk.1 (And.intro hpk.2.1 ?_))
          rw [List.append_assoc, List.cons_append, List.nil_append] at hpk
          exact hpk.2.2 }

theorem entity_trie_longest_match_deterministic (t : EntityTrie) (bs : List Nat) :
    (forall r1 r2, longestMatch t bs = r1 -> longestMatch t bs = r2 -> r1 = r2) /\
    (forall len val, longestMatch t bs = some (len, val) ->
      len <= bs.length /\
      walkTriePrefix t (bs.take len) = some val /\
      forall p vp suffix, bs = p ++ suffix -> walkTriePrefix t p = some vp ->
        p.length <= len) := by
  refine And.intro ?_ ?_
  { intro r1 r2 h1 h2
    rw [h1.symm, h2] }
  { intro len val hlm
    have hsound := longestMatchAux_sound t t [] none bs len val rfl
      (fun _ _ h => by cases h) hlm
    simp at hsound
    refine And.intro hsound.1 (And.intro hsound.2.2 ?_)
    intro p vp suffix hbs hp
    subst hbs
    have hge := longestMatchAux_prefix_ge t none 0 p suffix vp hp
    cases hge with
    | intro k hrest =>
      cases hrest with
      | intro v hv =>
        have heq : some (k, v) = some (len, val) := by
          rw [hv.1.symm]
          exact hlm
        cases heq
        simpa using hv.2 }

theorem entity_trie_non_entity_identity (t : EntityTrie) (bs : List Nat)
    (hno : NoTrieHit t bs) :
    decodeEntities t bs = bs := by
  induction bs with
  | nil => rfl
  | cons b rest ih =>
    simp [NoTrieHit] at hno
    unfold decodeEntities decodeEntitiesAux
    by_cases hb : b = 38
    { subst hb
      have hnone := hno.1 rfl
      simp [hnone]
      exact ih hno.2 }
    { have hne : (b == 38) = false := by
        cases h : (b == 38) with
        | false => rfl
        | true => exact False.elim (hb (beq_iff_eq.mp h))
      simp [hne]
      exact ih hno.2 }

def sampleEntityTrie : EntityTrie :=
  -- Encodes "&not" (172), "&not;" (172), "&notin;" (8713), "&amp;" (38), "&lt;" (60)
  let semiNotin := EntityTrie.node (some 8713) []
  let nNotin := EntityTrie.node none [(59, semiNotin)]
  let iNotin := EntityTrie.node none [(110, nNotin)]
  let semiNot := EntityTrie.node (some 172) []
  let tNot := EntityTrie.node (some 172) [(59, semiNot), (105, iNotin)]
  let oNot := EntityTrie.node none [(116, tNot)]
  let nRoot := EntityTrie.node none [(111, oNot)]
  let ampLeaf := EntityTrie.node (some 38) []
  let pAmp := EntityTrie.node none [(59, ampLeaf)]
  let mAmp := EntityTrie.node none [(112, pAmp)]
  let aRoot := EntityTrie.node none [(109, mAmp)]
  let ltLeaf := EntityTrie.node (some 60) []
  let tLt := EntityTrie.node none [(59, ltLeaf)]
  let lRoot := EntityTrie.node none [(116, tLt)]
  EntityTrie.node none [(110, nRoot), (97, aRoot), (108, lRoot)]

def notBytes : List Nat := [110, 111, 116]
def notSemiBytes : List Nat := [110, 111, 116, 59]
def notinSemiBytes : List Nat := [110, 111, 116, 105, 110, 59]

theorem entity_trie_prefers_longer_prefix :
    (forall (t : EntityTrie) (p suffix : List Nat) (vp : Nat),
      walkTriePrefix t p = some vp ->
      exists k v, longestMatch t (p ++ suffix) = some (k, v) /\ p.length <= k) /\
    longestMatch sampleEntityTrie notBytes = some (3, 172) /\
    longestMatch sampleEntityTrie notSemiBytes = some (4, 172) /\
    longestMatch sampleEntityTrie notinSemiBytes = some (6, 8713) := by
  refine And.intro ?_ (And.intro rfl (And.intro rfl rfl))
  intro t p suffix vp hp
  have h := longestMatchAux_prefix_ge t none 0 p suffix vp hp
  simpa [longestMatch] using h

-- (b) WebIDL receiver brand check & non-Node receiver dispatch

def dagInherits (parentOf : ParentMap) : Nat -> IfaceId -> IfaceId -> Bool
  | 0, recv, expected => recv == expected
  | fuel + 1, recv, expected =>
    if recv == expected then
      true
    else
      match parentOf recv with
      | some p => dagInherits parentOf fuel p expected
      | none => false

def brandOk (parentOf : ParentMap) (fuel : Nat) (recv expected : Nat) : Bool :=
  dagInherits parentOf fuel recv expected

-- Non-Node interface table:
-- 0: EventTarget, 1: Event, 2: CustomEvent <: Event, 3: UIEvent <: Event,
-- 4: XMLHttpRequestEventTarget <: EventTarget, 5: XMLHttpRequest <: XMLHttpRequestEventTarget,
-- 6: Headers, 7: URLSearchParams
def nonNodeParentOf : ParentMap
  | 0 => none
  | 1 => none
  | 2 => some 1
  | 3 => some 1
  | 4 => some 0
  | 5 => some 4
  | 6 => none
  | 7 => none
  | _ => none

def nonNodeRank : RankMap
  | 0 => 0
  | 1 => 0
  | 2 => 1
  | 3 => 1
  | 4 => 1
  | 5 => 2
  | 6 => 0
  | 7 => 0
  | _ => 0

theorem nonNodeParentOf_rank_decreases : RankDecreases nonNodeParentOf nonNodeRank := by
  intro i p hp
  cases i with
  | zero => simp [nonNodeParentOf] at hp
  | succ i1 =>
    cases i1 with
    | zero => simp [nonNodeParentOf] at hp
    | succ i2 =>
      cases i2 with
      | zero => simp [nonNodeParentOf] at hp; subst hp; decide
      | succ i3 =>
        cases i3 with
        | zero => simp [nonNodeParentOf] at hp; subst hp; decide
        | succ i4 =>
          cases i4 with
          | zero => simp [nonNodeParentOf] at hp; subst hp; decide
          | succ i5 =>
            cases i5 with
            | zero => simp [nonNodeParentOf] at hp; subst hp; decide
            | succ i6 =>
              cases i6 with
              | zero => simp [nonNodeParentOf] at hp
              | succ i7 =>
                cases i7 with
                | zero => simp [nonNodeParentOf] at hp
                | succ _ => simp [nonNodeParentOf] at hp

inductive DispatchStatus (alpha : Type) where
  | ok (val : alpha)
  | illegalInvocation
  | typeError
  | prototypePollutionBlocked
  deriving DecidableEq, Repr

structure NonNodeState where
  brands : ObjId -> Option IfaceId
  fields : ObjId -> Nat -> Nat

def setNonNodeField (s : NonNodeState) (o : ObjId) (f v : Nat) : NonNodeState :=
  { s with fields := fun o' f' => if o' == o && f' == f then v else s.fields o' f' }

def dispatchNonNodeGet (parentOf : ParentMap) (fuel : Nat) (expected : IfaceId)
    (field : Nat) (s : NonNodeState) (recv : ObjId) : DispatchStatus Nat :=
  match s.brands recv with
  | none => DispatchStatus.illegalInvocation
  | some b =>
    if brandOk parentOf fuel b expected then
      DispatchStatus.ok (s.fields recv field)
    else
      DispatchStatus.illegalInvocation

def dispatchNonNodeSet (parentOf : ParentMap) (fuel : Nat) (expected : IfaceId)
    (field : Nat) (s : NonNodeState) (recv : ObjId) (v : Nat) :
    DispatchStatus NonNodeState :=
  match s.brands recv with
  | none => DispatchStatus.illegalInvocation
  | some b =>
    if brandOk parentOf fuel b expected then
      DispatchStatus.ok (setNonNodeField s recv field v)
    else
      DispatchStatus.illegalInvocation

theorem webidl_brand_check_reflexive (parentOf : ParentMap) (fuel : Nat) (iface : IfaceId) :
    brandOk parentOf fuel iface iface = true := by
  cases fuel <;> simp [brandOk, dagInherits]

theorem webidl_brand_check_subtype_accepts (parentOf : ParentMap) (fuel : Nat)
    (child parent expected : IfaceId)
    (hpar : parentOf child = some parent)
    (hok : brandOk parentOf fuel parent expected = true) :
    brandOk parentOf (fuel + 1) child expected = true := by
  unfold brandOk dagInherits
  by_cases heq : child = expected
  { subst heq
    simp }
  { have hne : (child == expected) = false := by
      cases h : (child == expected) with
      | false => rfl
      | true => exact False.elim (heq (beq_iff_eq.mp h))
    simp [hne, hpar]
    exact hok }

theorem webidl_brand_check_unrelated_traps (parentOf : ParentMap) (fuel : Nat)
    (expected b : IfaceId) (field : Nat) (s : NonNodeState) (recv : ObjId) (v : Nat)
    (hb : s.brands recv = some b)
    (hbad : brandOk parentOf fuel b expected = false) :
    dispatchNonNodeGet parentOf fuel expected field s recv =
      DispatchStatus.illegalInvocation /\
    dispatchNonNodeSet parentOf fuel expected field s recv v =
      DispatchStatus.illegalInvocation /\
    brandOk nonNodeParentOf 16 6 1 = false /\
    brandOk nonNodeParentOf 16 5 6 = false /\
    brandOk nonNodeParentOf 16 1 5 = false := by
  refine And.intro ?_ (And.intro ?_ (And.intro rfl (And.intro rfl rfl)))
  { simp [dispatchNonNodeGet, hb, hbad] }
  { simp [dispatchNonNodeSet, hb, hbad] }

theorem webidl_non_node_dispatch_commutes_disjoint
    (parentOf : ParentMap) (fuel : Nat) (e1 e2 : IfaceId)
    (s : NonNodeState) (o1 o2 : ObjId) (b1 b2 : IfaceId)
    (f1 f2 v1 v2 : Nat)
    (ho : Not (o1 = o2))
    (hb1 : s.brands o1 = some b1) (hok1 : brandOk parentOf fuel b1 e1 = true)
    (hb2 : s.brands o2 = some b2) (hok2 : brandOk parentOf fuel b2 e2 = true) :
    exists s1 s2 s12 s21,
      dispatchNonNodeSet parentOf fuel e1 f1 s o1 v1 = DispatchStatus.ok s1 /\
      dispatchNonNodeSet parentOf fuel e2 f2 s1 o2 v2 = DispatchStatus.ok s12 /\
      dispatchNonNodeSet parentOf fuel e2 f2 s o2 v2 = DispatchStatus.ok s2 /\
      dispatchNonNodeSet parentOf fuel e1 f1 s2 o1 v1 = DispatchStatus.ok s21 /\
      s12.brands = s21.brands /\
      (forall o f, s12.fields o f = s21.fields o f) /\
      dispatchNonNodeGet parentOf fuel e2 f2 s1 o2 =
        dispatchNonNodeGet parentOf fuel e2 f2 s o2 := by
  let s1 := setNonNodeField s o1 f1 v1
  let s2 := setNonNodeField s o2 f2 v2
  let s12 := setNonNodeField s1 o2 f2 v2
  let s21 := setNonNodeField s2 o1 f1 v1
  have hd1 : dispatchNonNodeSet parentOf fuel e1 f1 s o1 v1 = DispatchStatus.ok s1 := by
    simp [dispatchNonNodeSet, hb1, hok1, s1]
  have hd12 : dispatchNonNodeSet parentOf fuel e2 f2 s1 o2 v2 = DispatchStatus.ok s12 := by
    have hb2' : s1.brands o2 = some b2 := hb2
    simp [dispatchNonNodeSet, hb2', hok2, s12]
  have hd2 : dispatchNonNodeSet parentOf fuel e2 f2 s o2 v2 = DispatchStatus.ok s2 := by
    simp [dispatchNonNodeSet, hb2, hok2, s2]
  have hd21 : dispatchNonNodeSet parentOf fuel e1 f1 s2 o1 v1 = DispatchStatus.ok s21 := by
    have hb1' : s2.brands o1 = some b1 := hb1
    simp [dispatchNonNodeSet, hb1', hok1, s21]
  refine Exists.intro s1 (Exists.intro s2 (Exists.intro s12 (Exists.intro s21
    (And.intro hd1 (And.intro hd12 (And.intro hd2 (And.intro hd21
      (And.intro rfl (And.intro ?_ ?_)))))))))
  { intro o f
    by_cases h1 : o = o1
    { subst h1
      simp [s12, s21, s1, s2, setNonNodeField, ho] }
    { simp [s12, s21, s1, s2, setNonNodeField, h1] } }
  { simp [dispatchNonNodeGet, hb2, hok2, s1, setNonNodeField, Ne.symm ho] }

-- (c) Generated arity guard, WebIDL argument coercion & 8 PrimordialCore preservation

inductive CoerceKind where
  | domString
  | usvString
  | boolean
  | cLong
  | cULong
  deriving DecidableEq, Repr

inductive JsArgVal where
  | intVal (n : Nat)
  | strVal (n : Nat)
  | loneSurrogate
  | boolVal (b : Bool)
  | undef
  | nullVal
  | bigIntVal (n : Nat)
  | symbolVal (id : Nat)
  deriving DecidableEq, Repr

def coerceOne : CoerceKind -> JsArgVal -> DispatchStatus Nat
  | CoerceKind.domString, JsArgVal.strVal n => DispatchStatus.ok n
  | CoerceKind.domString, JsArgVal.intVal n => DispatchStatus.ok n
  | CoerceKind.domString, JsArgVal.loneSurrogate => DispatchStatus.ok 55296
  | CoerceKind.domString, JsArgVal.boolVal b => DispatchStatus.ok (if b then 1 else 0)
  | CoerceKind.domString, JsArgVal.undef => DispatchStatus.ok 0
  | CoerceKind.domString, JsArgVal.nullVal => DispatchStatus.ok 0
  | CoerceKind.domString, JsArgVal.bigIntVal n => DispatchStatus.ok n
  | CoerceKind.domString, JsArgVal.symbolVal _ => DispatchStatus.typeError
  | CoerceKind.usvString, JsArgVal.loneSurrogate => DispatchStatus.ok 65533
  | CoerceKind.usvString, JsArgVal.strVal n => DispatchStatus.ok n
  | CoerceKind.usvString, JsArgVal.intVal n => DispatchStatus.ok n
  | CoerceKind.usvString, JsArgVal.boolVal b => DispatchStatus.ok (if b then 1 else 0)
  | CoerceKind.usvString, JsArgVal.undef => DispatchStatus.ok 0
  | CoerceKind.usvString, JsArgVal.nullVal => DispatchStatus.ok 0
  | CoerceKind.usvString, JsArgVal.bigIntVal n => DispatchStatus.ok n
  | CoerceKind.usvString, JsArgVal.symbolVal _ => DispatchStatus.typeError
  | CoerceKind.boolean, JsArgVal.boolVal b => DispatchStatus.ok (if b then 1 else 0)
  | CoerceKind.boolean, JsArgVal.intVal n => DispatchStatus.ok (if n == 0 then 0 else 1)
  | CoerceKind.boolean, JsArgVal.strVal n => DispatchStatus.ok (if n == 0 then 0 else 1)
  | CoerceKind.boolean, JsArgVal.loneSurrogate => DispatchStatus.ok 1
  | CoerceKind.boolean, JsArgVal.undef => DispatchStatus.ok 0
  | CoerceKind.boolean, JsArgVal.nullVal => DispatchStatus.ok 0
  | CoerceKind.boolean, JsArgVal.bigIntVal n => DispatchStatus.ok (if n == 0 then 0 else 1)
  | CoerceKind.boolean, JsArgVal.symbolVal _ => DispatchStatus.ok 1
  | CoerceKind.cLong, JsArgVal.intVal n => DispatchStatus.ok (n % 4294967296)
  | CoerceKind.cLong, JsArgVal.boolVal b => DispatchStatus.ok (if b then 1 else 0)
  | CoerceKind.cLong, JsArgVal.strVal n => DispatchStatus.ok (n % 4294967296)
  | CoerceKind.cLong, JsArgVal.loneSurrogate => DispatchStatus.ok 0
  | CoerceKind.cLong, JsArgVal.undef => DispatchStatus.ok 0
  | CoerceKind.cLong, JsArgVal.nullVal => DispatchStatus.ok 0
  | CoerceKind.cLong, JsArgVal.bigIntVal _ => DispatchStatus.typeError
  | CoerceKind.cLong, JsArgVal.symbolVal _ => DispatchStatus.typeError
  | CoerceKind.cULong, JsArgVal.intVal n => DispatchStatus.ok (n % 4294967296)
  | CoerceKind.cULong, JsArgVal.boolVal b => DispatchStatus.ok (if b then 1 else 0)
  | CoerceKind.cULong, JsArgVal.strVal n => DispatchStatus.ok (n % 4294967296)
  | CoerceKind.cULong, JsArgVal.loneSurrogate => DispatchStatus.ok 0
  | CoerceKind.cULong, JsArgVal.undef => DispatchStatus.ok 0
  | CoerceKind.cULong, JsArgVal.nullVal => DispatchStatus.ok 0
  | CoerceKind.cULong, JsArgVal.bigIntVal _ => DispatchStatus.typeError
  | CoerceKind.cULong, JsArgVal.symbolVal _ => DispatchStatus.typeError

def coerceArgList : List CoerceKind -> List JsArgVal -> DispatchStatus (List Nat)
  | [], _ => DispatchStatus.ok []
  | k :: ks, [] =>
    match coerceOne k JsArgVal.undef with
    | DispatchStatus.ok v =>
      match coerceArgList ks [] with
      | DispatchStatus.ok vs => DispatchStatus.ok (v :: vs)
      | DispatchStatus.typeError => DispatchStatus.typeError
      | DispatchStatus.illegalInvocation => DispatchStatus.illegalInvocation
      | DispatchStatus.prototypePollutionBlocked => DispatchStatus.prototypePollutionBlocked
    | DispatchStatus.typeError => DispatchStatus.typeError
    | DispatchStatus.illegalInvocation => DispatchStatus.illegalInvocation
    | DispatchStatus.prototypePollutionBlocked => DispatchStatus.prototypePollutionBlocked
  | k :: ks, a :: rest =>
    match coerceOne k a with
    | DispatchStatus.ok v =>
      match coerceArgList ks rest with
      | DispatchStatus.ok vs => DispatchStatus.ok (v :: vs)
      | DispatchStatus.typeError => DispatchStatus.typeError
      | DispatchStatus.illegalInvocation => DispatchStatus.illegalInvocation
      | DispatchStatus.prototypePollutionBlocked => DispatchStatus.prototypePollutionBlocked
    | DispatchStatus.typeError => DispatchStatus.typeError
    | DispatchStatus.illegalInvocation => DispatchStatus.illegalInvocation
    | DispatchStatus.prototypePollutionBlocked => DispatchStatus.prototypePollutionBlocked

def headOrZero : List Nat -> Nat
  | [] => 0
  | v :: _ => v

def checkArityAndCoerce (minArity : Nat) (kinds : List CoerceKind) (args : List JsArgVal)
    (st : HeapState) (targetObj : ObjId) (propKey : Key) :
    Prod (DispatchStatus (List Nat)) HeapState :=
  if args.length < minArity then
    (DispatchStatus.typeError, st)
  else
    match coerceArgList kinds args with
    | DispatchStatus.ok vals =>
      match writeProp st targetObj propKey (headOrZero vals) with
      | GuardResult.ok st' => (DispatchStatus.ok vals, st')
      | GuardResult.prototypePollutionBlocked =>
        (DispatchStatus.prototypePollutionBlocked, st)
    | DispatchStatus.typeError => (DispatchStatus.typeError, st)
    | DispatchStatus.illegalInvocation => (DispatchStatus.illegalInvocation, st)
    | DispatchStatus.prototypePollutionBlocked =>
      (DispatchStatus.prototypePollutionBlocked, st)

def PrimordialCore8 (st : HeapState) : Prop :=
  forall o : ObjId, o < 8 -> st.isPrimordial o = true

theorem webidl_arity_guard_rejects_underflow (minArity : Nat) (kinds : List CoerceKind)
    (args : List JsArgVal) (st : HeapState) (targetObj : ObjId) (propKey : Key)
    (hlt : args.length < minArity) :
    checkArityAndCoerce minArity kinds args st targetObj propKey =
      (DispatchStatus.typeError, st) := by
  simp [checkArityAndCoerce, hlt]

theorem webidl_arity_guard_accepts_sufficient (minArity : Nat) (kinds : List CoerceKind)
    (args : List JsArgVal) (st : HeapState) (targetObj : ObjId) (propKey : Key)
    (vals : List Nat)
    (hge : minArity <= args.length)
    (hcoerce : coerceArgList kinds args = DispatchStatus.ok vals)
    (hnp : st.isPrimordial targetObj = false) :
    exists st',
      checkArityAndCoerce minArity kinds args st targetObj propKey =
        (DispatchStatus.ok vals, st') /\
      PrimordialsPreserved st st' := by
  have hnlt : Not (args.length < minArity) := Nat.not_lt_of_le hge
  have hw := writeProp_non_primordial_succeeds st targetObj propKey (headOrZero vals) hnp
  cases hw with
  | intro st' hst' =>
    refine Exists.intro st' (And.intro ?_ ?_)
    { simp [checkArityAndCoerce, hnlt, hcoerce, hst'.1] }
    { exact writeProp_ok_preserves_primordials st st' targetObj propKey (headOrZero vals) hst'.1 }

theorem webidl_coercion_wrapper_preserves_primordials (minArity : Nat)
    (kinds : List CoerceKind) (args : List JsArgVal)
    (st : HeapState) (targetObj : ObjId) (propKey : Key) :
    let st' := (checkArityAndCoerce minArity kinds args st targetObj propKey).2
    PrimordialsPreserved st st' /\
    (PrimordialCore8 st -> forall o k, o < 8 -> st'.props o k = st.props o k) := by
  have hpres : PrimordialsPreserved st
      (checkArityAndCoerce minArity kinds args st targetObj propKey).2 := by
    unfold checkArityAndCoerce
    by_cases hlt : args.length < minArity
    { simp [hlt]
      exact And.intro rfl (fun _ _ _ => rfl) }
    { simp [hlt]
      cases hco : coerceArgList kinds args with
      | ok vals =>
        dsimp
        cases hw : writeProp st targetObj propKey (headOrZero vals) with
        | ok st1 =>
          exact writeProp_ok_preserves_primordials st st1 targetObj propKey _ hw
        | prototypePollutionBlocked =>
          exact And.intro rfl (fun _ _ _ => rfl)
      | typeError =>
        exact And.intro rfl (fun _ _ _ => rfl)
      | illegalInvocation =>
        exact And.intro rfl (fun _ _ _ => rfl)
      | prototypePollutionBlocked =>
        exact And.intro rfl (fun _ _ _ => rfl) }
  refine And.intro hpres ?_
  intro h8 o k ho
  exact hpres.2 o k (h8 o ho)

-- Paired negative knockouts for Family 13:
-- (1) Naive first-match entity trie stops at "&not" instead of "&notin;".
-- (2) Exact-only brand check falsely rejects "CustomEvent <: Event".
-- (3) Unchecked brand dispatch permits cross-interface Headers -> XMLHttpRequest mutation.

theorem first_match_trie_breaks_longest_match :
    longestMatch sampleEntityTrie notinSemiBytes = some (6, 8713) /\
    firstMatch sampleEntityTrie notinSemiBytes = some (3, 172) /\
    Not (firstMatch sampleEntityTrie notinSemiBytes =
         longestMatch sampleEntityTrie notinSemiBytes) := by
  refine And.intro rfl (And.intro rfl ?_)
  intro h
  cases h

def exactBrandOk (recv expected : IfaceId) : Bool :=
  recv == expected

def exactOnlyDispatchGet (expected : IfaceId) (field : Nat)
    (s : NonNodeState) (recv : ObjId) : DispatchStatus Nat :=
  match s.brands recv with
  | none => DispatchStatus.illegalInvocation
  | some b =>
    if exactBrandOk b expected then
      DispatchStatus.ok (s.fields recv field)
    else
      DispatchStatus.illegalInvocation

theorem exact_only_brand_breaks_subtype_dispatch :
    let s : NonNodeState := { brands := fun o => if o == 10 then some 2 else none
                            , fields := fun _ _ => 42 }
    brandOk nonNodeParentOf 16 2 1 = true /\
    dispatchNonNodeGet nonNodeParentOf 16 1 0 s 10 = DispatchStatus.ok 42 /\
    exactBrandOk 2 1 = false /\
    exactOnlyDispatchGet 1 0 s 10 = DispatchStatus.illegalInvocation /\
    Not (exactOnlyDispatchGet 1 0 s 10 =
         dispatchNonNodeGet nonNodeParentOf 16 1 0 s 10) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl (And.intro rfl ?_)))
  intro h
  cases h

def uncheckedDispatchSet (field : Nat) (s : NonNodeState) (recv : ObjId) (v : Nat) :
    DispatchStatus NonNodeState :=
  DispatchStatus.ok (setNonNodeField s recv field v)

theorem unchecked_brand_allows_cross_interface_confusion :
    let s : NonNodeState := { brands := fun o => if o == 20 then some 6 else none
                            , fields := fun _ _ => 0 }
    dispatchNonNodeSet nonNodeParentOf 16 5 3 s 20 99 =
      DispatchStatus.illegalInvocation /\
    uncheckedDispatchSet 3 s 20 99 =
      DispatchStatus.ok (setNonNodeField s 20 3 99) /\
    (setNonNodeField s 20 3 99).fields 20 3 = 99 /\
    Not (uncheckedDispatchSet 3 s 20 99 =
         dispatchNonNodeSet nonNodeParentOf 16 5 3 s 20 99) := by
  refine And.intro rfl (And.intro rfl (And.intro rfl ?_))
  intro h
  cases h

end BlindBrowserSeamConfluence
