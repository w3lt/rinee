import Lake
open Lake DSL

package «rin-wire» where
  leanOptions := #[⟨`autoImplicit, false⟩]

require mathlib from git
  "https://github.com/leanprover-community/mathlib4.git" @ "v4.36.0"

@[default_target]
lean_lib RinWire

lean_exe «rin-wire» where
  root := `Main
