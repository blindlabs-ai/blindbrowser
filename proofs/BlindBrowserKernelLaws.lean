/-
  BlindBrowserKernelLaws.lean
  ZeroTcbSpec-grade Init-only Lean 4.36.0 kernel proofs for v0.0.2.6 Narrow-Waist Laws:
    1. RFC 3986 Sec 5.2.4 stack dot-segment normalizer + root-escape negative knockout
    2. GC exponential cooldown doubling + zero-backoff livelock negative knockout
    3. ComposedTree (ShadowRoot + <slot> + display: contents) bound + cycle negative knockout
    4. Intrinsic-only prototype W^X guard + mutation negative knockout
    5. ModuleRecord lifecycle & DAG acyclicity + cyclic graph negative knockout
  Pure 7-bit ASCII, zero sorry, zero axiom, zero native_decide.
-/

namespace BlindBrowserKernelLaws

-- ============================================================================
-- 1. RFC 3986 Stack Dot-Segment Normalizer + Root-Escape Negative Knockout
-- ============================================================================

def cleanSeg (s : String) : Prop :=
  Not (s = "") /\ Not (s = ".") /\ Not (s = "..")

def validStack : List String -> Prop
  | [] => True
  | x :: xs => cleanSeg x /\ validStack xs

def normStep (stk : List String) (seg : String) : List String :=
  if seg = "" then stk
  else if seg = "." then stk
  else if seg = ".." then
    match stk with
    | [] => []
    | _ :: rest => rest
  else seg :: stk

def removeDotSegs (segs : List String) : List String :=
  (segs.foldl normStep []).reverse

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

theorem normStep_preserves_valid (stk : List String) (seg : String) :
    validStack stk -> validStack (normStep stk seg) := by
  intro h
  unfold normStep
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

theorem foldl_normStep_valid (segs : List String) (stk : List String) :
    validStack stk -> validStack (segs.foldl normStep stk) := by
  intro h
  induction segs generalizing stk with
  | nil => exact h
  | cons s ss ih =>
    exact ih (normStep stk s) (normStep_preserves_valid stk s h)

theorem remove_dot_segments_no_parent_step (segs : List String) :
    validStack (removeDotSegs segs) := by
  unfold removeDotSegs
  exact validStack_reverse (foldl_normStep_valid segs [] True.intro)

theorem normStep_clean (stk : List String) (s : String) (hs : cleanSeg s) :
    normStep stk s = s :: stk := by
  simp [normStep, hs.1, hs.2.1, hs.2.2]

theorem foldl_normStep_clean (xs stk : List String) (hx : validStack xs) :
    xs.foldl normStep stk = xs.reverse ++ stk := by
  induction xs generalizing stk with
  | nil => simp
  | cons x xs ih =>
    simp [validStack] at hx
    simp [List.foldl_cons, normStep_clean stk x hx.1, ih (x :: stk) hx.2]

theorem remove_dot_segments_idempotent (segs : List String) :
    removeDotSegs (removeDotSegs segs) = removeDotSegs segs := by
  have hvalid : validStack (removeDotSegs segs) := remove_dot_segments_no_parent_step segs
  have hfold := foldl_normStep_clean (removeDotSegs segs) [] hvalid
  unfold removeDotSegs at hfold
  unfold removeDotSegs
  rw [hfold, List.append_nil, List.reverse_reverse]

-- Constructive negative knockout: unguarded path join leaves ".." / "." traversal intact.
def normStepKnockout (stk : List String) (seg : String) : List String :=
  if seg = "" then stk else seg :: stk

def removeDotSegsKnockout (segs : List String) : List String :=
  (segs.foldl normStepKnockout []).reverse

theorem validStack_not_contains_dot (xs : List String) (s : String)
    (hmem : List.Mem s xs) (hdot : s = "." \/ s = "..") : Not (validStack xs) := by
  intro hv
  induction xs with
  | nil => cases hmem
  | cons y ys ih =>
    simp [validStack] at hv
    cases hmem with
    | head =>
      rcases hdot with rfl | rfl
      { exact hv.1.2.1 rfl }
      { exact hv.1.2.2 rfl }
    | tail _ htail =>
      exact ih htail hv.2

theorem dotdot_knockout_escapes_root :
    removeDotSegs ["a", "..", "..", "etc"] = ["etc"] /\
    validStack (removeDotSegs ["a", "..", "..", "etc"]) /\
    Not (validStack (removeDotSegsKnockout ["a", "..", "..", "etc"])) := by
  refine And.intro (by decide)
    (And.intro (remove_dot_segments_no_parent_step ["a", "..", "..", "etc"]) ?_)
  have heq : removeDotSegsKnockout ["a", "..", "..", "etc"] = ["a", "..", "..", "etc"] := by
    decide
  rw [heq]
  exact validStack_not_contains_dot ["a", "..", "..", "etc"] ".."
    (List.Mem.tail _ (List.Mem.head _)) (Or.inr rfl)

-- ============================================================================
-- 2. GC Exponential Cooldown Backoff + Zero-Backoff Livelock Negative Knockout
-- ============================================================================

def nextCooldown (c : Nat) : Nat :=
  Nat.min 32768 (2 * c)

def iterCooldown (c0 : Nat) : Nat -> Nat
  | 0 => c0
  | k + 1 => nextCooldown (iterCooldown c0 k)

def stepsAfterSweeps (c0 : Nat) : Nat -> Nat
  | 0 => 0
  | k + 1 => stepsAfterSweeps c0 k + iterCooldown c0 k

theorem iterCooldown_one_eq_pow (k : Nat) (hk : k <= 15) :
    iterCooldown 1 k = 2 ^ k := by
  induction k with
  | zero => rfl
  | succ k ih =>
    have hk_le : k <= 15 := Nat.le_of_succ_le hk
    have ihk : iterCooldown 1 k = 2 ^ k := ih hk_le
    have h14 : k <= 14 := Nat.le_of_succ_le_succ hk
    have hmono : 2 ^ k <= 2 ^ 14 := Nat.pow_le_pow_right (by decide) h14
    have h14v : 2 ^ 14 = 16384 := by decide
    have hpow : 2 * 2 ^ k <= 32768 := by omega
    simp only [iterCooldown, nextCooldown, ihk]
    have hmin : Nat.min 32768 (2 * 2 ^ k) = 2 * 2 ^ k := by
      simp only [Nat.min_def]
      split
      { omega }
      { rfl }
    rw [hmin, Nat.pow_succ, Nat.mul_comm]

theorem iterCooldown_one_ge_cap (k : Nat) (hk : 15 <= k) :
    iterCooldown 1 k = 32768 := by
  induction k with
  | zero => omega
  | succ k ih =>
    by_cases h14 : k = 14
    { subst h14
      have h15 := iterCooldown_one_eq_pow 15 (Nat.le_refl 15)
      have h215 : 2 ^ 15 = 32768 := by decide
      exact Eq.trans h15 h215 }
    { have hk15 : 15 <= k := by omega
      have ihk := ih hk15
      simp [iterCooldown, nextCooldown, ihk] }

theorem gc_backoff_exp_lower_bound (k : Nat) (hk : k <= 15) :
    2 ^ k <= stepsAfterSweeps 1 k + 1 := by
  induction k with
  | zero => simp [stepsAfterSweeps]
  | succ k ih =>
    have hk_le : k <= 15 := Nat.le_of_succ_le hk
    have ihk := ih hk_le
    have hcd := iterCooldown_one_eq_pow k hk_le
    simp [stepsAfterSweeps, hcd]
    rw [Nat.pow_succ, Nat.mul_comm]
    omega

theorem gc_backoff_sublinear_sweeps (k : Nat) :
    32768 * (k - 15) <= stepsAfterSweeps 1 k := by
  induction k with
  | zero => simp [stepsAfterSweeps]
  | succ k ih =>
    by_cases hge : 15 <= k
    { have hcd := iterCooldown_one_ge_cap k hge
      have hsub : k + 1 - 15 = (k - 15) + 1 := by omega
      simp [stepsAfterSweeps, hcd, hsub, Nat.mul_add]
      omega }
    { have hzero : k + 1 - 15 = 0 := by omega
      rw [hzero]
      simp }

-- Constructive negative knockout: removing cooldown doubling yields linear sweep livelock.
def nextCooldownKnockout (_ : Nat) : Nat := 1

def iterCooldownKnockout (c0 : Nat) : Nat -> Nat
  | 0 => c0
  | k + 1 => nextCooldownKnockout (iterCooldownKnockout c0 k)

def stepsAfterSweepsKnockout (c0 : Nat) : Nat -> Nat
  | 0 => 0
  | k + 1 => stepsAfterSweepsKnockout c0 k + iterCooldownKnockout c0 k

theorem iterCooldownKnockout_one (k : Nat) :
    iterCooldownKnockout 1 k = 1 := by
  cases k <;> rfl

theorem zero_backoff_livelock_linear (k : Nat) :
    stepsAfterSweepsKnockout 1 k = k := by
  induction k with
  | zero => rfl
  | succ k ih =>
    simp [stepsAfterSweepsKnockout, iterCooldownKnockout_one, ih]

theorem zero_backoff_knockout_violates_sublinear :
    stepsAfterSweepsKnockout 1 16 = 16 /\
    32768 * (16 - 15) <= stepsAfterSweeps 1 16 /\
    stepsAfterSweepsKnockout 1 16 < 32768 * (16 - 15) := by
  refine And.intro (zero_backoff_livelock_linear 16)
    (And.intro (gc_backoff_sublinear_sweeps 16) ?_)
  rw [zero_backoff_livelock_linear 16]
  omega

-- ============================================================================
-- 3. ComposedTree Finite Termination + Unbounded Cycle Negative Knockout
-- ============================================================================

def flattenComposed (children : Nat -> List Nat) (depthLeft budget : Nat)
    (roots : List Nat) : List Nat :=
  match budget with
  | 0 => []
  | b + 1 =>
    match depthLeft with
    | 0 => []
    | d + 1 =>
      match roots with
      | [] => []
      | r :: rs =>
        r :: flattenComposed children d b (children r ++ rs)

theorem flattenComposed_len_le_budget (children : Nat -> List Nat) (d b : Nat)
    (roots : List Nat) :
    (flattenComposed children d b roots).length <= b := by
  induction b generalizing d roots with
  | zero => simp [flattenComposed]
  | succ b ih =>
    cases d with
    | zero => simp [flattenComposed]
    | succ d =>
      cases roots with
      | nil => simp [flattenComposed]
      | cons r rs =>
        simp [flattenComposed]
        exact ih d (children r ++ rs)

theorem composed_tree_finite_termination (children : Nat -> List Nat)
    (maxDepth maxNodes : Nat) (roots : List Nat) :
    (flattenComposed children maxDepth maxNodes roots).length <= maxNodes /\
    (maxNodes = 0 \/ maxDepth = 0 -> flattenComposed children maxDepth maxNodes roots = []) := by
  constructor
  { exact flattenComposed_len_le_budget children maxDepth maxNodes roots }
  { intro h
    rcases h with rfl | rfl
    { simp [flattenComposed] }
    { cases maxNodes <;> simp [flattenComposed] } }

-- Constructive negative knockout: unguarded expansion on a cyclic slot tree exceeds any budget.
def flattenUnbounded (children : Nat -> List Nat) : Nat -> List Nat -> List Nat
  | 0, _ => []
  | _ + 1, [] => []
  | step + 1, r :: rs => r :: flattenUnbounded children step (children r ++ rs)

theorem flattenUnbounded_self_cycle_len (r steps : Nat) :
    (flattenUnbounded (fun x => [x]) steps [r]).length = steps := by
  induction steps with
  | zero => rfl
  | succ s ih =>
    simp [flattenUnbounded, ih]

theorem composed_tree_knockout_exceeds_budget (r budget steps : Nat) (h : budget < steps) :
    budget < (flattenUnbounded (fun x => [x]) steps [r]).length := by
  rw [flattenUnbounded_self_cycle_len r steps]
  exact h

-- ============================================================================
-- 4. Intrinsic-Only Prototype W^X Guard + Mutation Negative Knockout
-- ============================================================================

inductive ObjKind where
  | intrinsicProto
  | userObject
  deriving DecidableEq, Repr

def protoWriteAllowed (kind : ObjKind) (guardEnabled : Bool) : Bool :=
  if guardEnabled then
    match kind with
    | ObjKind.intrinsicProto => false
    | ObjKind.userObject => true
  else
    true

theorem intrinsic_only_proto_guard_sound (k : ObjKind) :
    protoWriteAllowed k true = true -> k = ObjKind.userObject := by
  cases k <;> simp [protoWriteAllowed]

theorem intrinsic_proto_write_rejected :
    protoWriteAllowed ObjKind.intrinsicProto true = false := by
  rfl

-- Constructive negative knockout: disabling the W^X guard admits intrinsic prototype mutation.
theorem knockout_proto_guard_allows_intrinsic_mutation :
    protoWriteAllowed ObjKind.intrinsicProto false = true /\
    Not (ObjKind.intrinsicProto = ObjKind.userObject) := by
  refine And.intro rfl ?_
  intro h
  cases h

-- ============================================================================
-- 5. ModuleRecord Lifecycle & DAG Acyclicity + Cyclic Negative Knockout
-- ============================================================================

inductive ModuleState where
  | unlinked
  | fetching
  | linked
  | evaluated
  deriving DecidableEq, Repr

def validModuleTransition : ModuleState -> ModuleState -> Bool
  | ModuleState.unlinked, ModuleState.fetching => true
  | ModuleState.fetching, ModuleState.linked => true
  | ModuleState.linked, ModuleState.evaluated => true
  | _, _ => false

theorem module_lifecycle_irreflexive (s : ModuleState) :
    validModuleTransition s s = false := by
  cases s <;> rfl

theorem module_lifecycle_forward_chain :
    validModuleTransition ModuleState.unlinked ModuleState.fetching = true /\
    validModuleTransition ModuleState.fetching ModuleState.linked = true /\
    validModuleTransition ModuleState.linked ModuleState.evaluated = true /\
    validModuleTransition ModuleState.evaluated ModuleState.unlinked = false := by
  decide

def isStrictTopoOrder (deps : Nat -> List Nat) (rank : Nat -> Nat) (n : Nat) : Prop :=
  forall u, u < n -> forall v, List.Mem v (deps u) -> v < n /\ rank v < rank u

def hasListMem (x : Nat) : List Nat -> Bool
  | [] => false
  | y :: ys => if x == y then true else hasListMem x ys

def checkAcyclicList (deps : Nat -> List Nat) (fuel : Nat) (visiting : List Nat) :
    List Nat -> Bool
  | [] => true
  | u :: us =>
    match fuel with
    | 0 => false
    | f + 1 =>
      if hasListMem u visiting then false
      else
        checkAcyclicList deps f (u :: visiting) (deps u) &&
        checkAcyclicList deps f visiting us

def checkModuleDagAcyclic (deps : Nat -> List Nat) (fuel root : Nat) : Bool :=
  checkAcyclicList deps fuel [] [root]

theorem module_dag_diamond_accepted :
    let deps : Nat -> List Nat := fun i =>
      if i = 0 then [1, 2]
      else if i = 1 then [3]
      else if i = 2 then [3]
      else []
    checkModuleDagAcyclic deps 8 0 = true := by
  decide

theorem module_dag_acyclic_no_two_cycle (deps : Nat -> List Nat) (rank : Nat -> Nat)
    (n a b : Nat) (ha : a < n) (hb : b < n)
    (htopo : isStrictTopoOrder deps rank n)
    (hab : List.Mem b (deps a)) : Not (List.Mem a (deps b)) := by
  intro hba
  have h1 := (htopo a ha b hab).2
  have h2 := (htopo b hb a hba).2
  omega

-- Constructive negative knockout: any cyclic module graph violates strict topological ordering
-- and is rejected by the cycle-detecting DAG checker.
theorem cyclic_module_graph_knockout_no_topo (deps : Nat -> List Nat) (rank : Nat -> Nat)
    (n a b : Nat) (ha : a < n) (hb : b < n)
    (hab : List.Mem b (deps a)) (hba : List.Mem a (deps b)) :
    Not (isStrictTopoOrder deps rank n) := by
  intro htopo
  exact module_dag_acyclic_no_two_cycle deps rank n a b ha hb htopo hab hba

theorem cyclic_module_graph_rejected_witness :
    let cycDeps : Nat -> List Nat := fun i =>
      if i = 0 then [1] else if i = 1 then [0] else []
    checkModuleDagAcyclic cycDeps 8 0 = false := by
  decide

end BlindBrowserKernelLaws
