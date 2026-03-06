use crate::{
	actions::{ReasoningEngine, PostingActions},
	constraints::{Constraint, IntModelActions, IntSolverActions, Propagator, SimplificationStatus},
	lower::{LoweringContext, LoweringError},
	IntVal,
};

use crate::solver::activation_list::IntPropCond;

use crate::solver::IntLitMeaning;

use super::game::Game;

// JD Note: This contains all the data that the NoOpponentCycleWithInt
// constraint/propagator needs to function.
#[derive(Debug, Clone)]
pub struct NoOpponentCycleWithInt<IV> {
    pub(crate) vertices: Vec<IV>,
    pub(crate) game: Game,
}

impl<I, E> Propagator<E> for NoOpponentCycleWithInt<I>
where
	I: IntSolverActions<E>,
	E: ReasoningEngine,
{
	fn initialize(&mut self, ctx: &mut E::InitializationCtx<'_>) {
        for v in &self.vertices {
            v.enqueue_when(ctx, IntPropCond::Fixed);
        }
    }

	fn propagate(
		&mut self,
		ctx: &mut E::PropagationCtx<'_>,
	) -> Result<(), <E as ReasoningEngine>::Conflict> {
		let n = self.game.num_vertices();

		// Cache current vertex assignments (fixed => Some(IntVal), else None)
		let mut v_val: Vec<Option<IntVal>> = vec![None; n];
		for v in 0..n {
			v_val[v] = self.vertices[v].val(ctx);
		}

		let mut path_v: Vec<usize> = Vec::new();
		let mut path_choice: Vec<IntVal> = Vec::new();
		let mut in_stack: Vec<bool> = vec![false; n];

		// Start DFS from every vertex that is currently "active" (under fixed value).
		for v in 0..n {
			if self.is_active(v, v_val[v]) {
				self.noceager_dfs_int::<E>(
					ctx,
					&v_val,
					&mut path_v,
					&mut path_choice,
					&mut in_stack,
					v,
					None,
				)?;
			}
		}

		Ok(())
	}
}

impl<I> NoOpponentCycleWithInt<I> {
    #[inline]
    fn is_even(&self, v: usize) -> bool {
        self.game.owner(v) == self.game.player_sat()
    }

    #[inline]
	fn is_active(&self, v: usize, v_val: Option<IntVal>) -> bool {
		let Some(x) = v_val else { return false };
		let x: i64 = x.into();

		if self.is_even(v) {
			x != 0
		} else {
			x == 1
		}
	}

    #[inline]
	fn succ_of_even(&self, v: usize, v_val: Option<IntVal>) -> Option<usize> {
		if !self.is_even(v) {
			return None;
		}
		let k: i64 = v_val?.into();
		if k >= 1 && k <= self.game.num_vertices() as i64 {
			Some((k - 1) as usize)
		} else {
			None
		}
	}

    #[inline]
	fn cycle_is_forbidden_by_parity_vertices(&self, cycle_vertices: &[usize]) -> bool {
		let mut maxp = i64::MIN;
		for &u in cycle_vertices {
			maxp = maxp.max(self.game.prior(u));
		}
		(maxp & 1) == 1
	}

	// ---------------------------------
	// NOCEager DFS
	// ---------------------------------
	fn noceager_dfs_int<E: ReasoningEngine>(
		&self,
		ctx: &mut <E as ReasoningEngine>::PropagationCtx<'_>,
		v_val: &[Option<IntVal>],
		path_v: &mut Vec<usize>,
        path_choice: &mut Vec<IntVal>,
		in_stack: &mut [bool],
		v: usize,
		parent: Option<usize>,
	) -> Result<(), <E as ReasoningEngine>::Conflict>
	where
		I: IntSolverActions<E>,
	{
		// 1) cycle check
		if in_stack[v] {
			let start = path_v
				.iter()
				.position(|&x| x == v)
				.expect("in_stack[v] implies v is on path_v");

			let cycle_vertices = &path_v[start..];
            if self.cycle_is_forbidden_by_parity_vertices(cycle_vertices) {
                // build reason: all fixed choices along the cycle suffix
                let mut reason: Vec<E::Atom> = Vec::new();
                for (&u, &val_u) in path_v[start..].iter().zip(path_choice[start..].iter()) {
                    reason.push(self.vertices[u].lit(ctx, IntLitMeaning::Eq(val_u)));
                }

                // forbid the parent choice leading into v
                if let Some(p) = parent {
                    if self.is_even(p) {
                        // even parent chose successor v  <=>  V[p] == (v+1)
                        let forbid_val: IntVal = (v as i64 + 1).into();
                        self.vertices[p].remove_val(ctx, forbid_val, reason)?;
                    } else {
                        // odd parent active <=> V[p] == 1, forbid by deactivating parent
                        self.vertices[p].remove_val(ctx, 1.into(), reason)?;
                    }
                }
            }
            return Ok(());
        }
        
        // (2) Eager expansion requires v to be fixed & active
        let vv = match v_val[v] {
			Some(x) => x,
			None => return Ok(()),
		};
		if !self.is_active(v, Some(vv)) {
			return Ok(());
		}

        // push
        in_stack[v] = true;
        path_v.push(v);
        path_choice.push(vv);

        if self.is_even(v) {
			// even: follow chosen successor only
			if let Some(w) = self.succ_of_even(v, Some(vv)) {
				self.noceager_dfs_int::<E>(ctx, v_val, path_v, path_choice, in_stack, w, Some(v))?;
			}
		} else {
			// odd: active => traverse all successors
			for &e in self.game.out_edges(v) {
				let w = self.game.target(e);
				self.noceager_dfs_int::<E>(ctx, v_val, path_v, path_choice, in_stack, w, Some(v))?;
			}
		}

        // pop
        path_choice.pop();
        path_v.pop();
        in_stack[v] = false;

        Ok(())
	}
}

impl<I, E> Constraint<E> for NoOpponentCycleWithInt<I>
where
	E: ReasoningEngine,
	I: IntModelActions<E>,
{
	fn simplify(
		&mut self,
		ctx: &mut E::PropagationCtx<'_>,
	) -> Result<SimplificationStatus, <E as ReasoningEngine>::Conflict> {
		self.propagate(ctx)?;
		Ok(SimplificationStatus::NoFixpoint)
	}

	fn to_solver(&self, ctx: &mut LoweringContext<'_>) -> Result<(), LoweringError> {
		let vertices: Vec<_> = self
			.vertices
			.iter()
			.map(|v| ctx.solver_view(v.clone().into()))
			.collect();

		ctx.add_propagator(Box::new(NoOpponentCycleWithInt {
			vertices,
			game: self.game.clone(),
		}));
		Ok(())
	}
}