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

end BlindBrowserSeamConfluence
