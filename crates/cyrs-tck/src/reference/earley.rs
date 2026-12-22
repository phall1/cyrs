//! Earley recogniser over the parser half of the reference grammar.
//!
//! Earley handles the grammar's left recursion and ambiguity directly, which
//! is why no rewriting of `valueExpression` is needed.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::g4::{Expr, Grammar};

/// Grammar symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sym {
    /// Terminal, index into [`Bnf::terminals`].
    T(u32),
    /// Nonterminal, index into [`Bnf::nonterminals`].
    N(u32),
}

/// One BNF production.
#[derive(Debug, Clone)]
pub struct Production {
    /// Left-hand side.
    pub lhs: u32,
    /// Right-hand side.
    pub rhs: Vec<Sym>,
}

/// The grammar flattened to plain BNF.
#[derive(Debug)]
pub struct Bnf {
    /// Token names.
    pub terminals: Vec<String>,
    /// Rule names; synthesised helpers are `rule#n`.
    pub nonterminals: Vec<String>,
    /// All productions.
    pub productions: Vec<Production>,
    /// Production indices by left-hand side.
    pub by_lhs: Vec<Vec<u32>>,
    /// Start symbol.
    pub start: u32,
    nullable: Vec<bool>,
    terminal_ids: HashMap<String, u32>,
}

impl Bnf {
    /// Flatten `grammar`, keeping only rules reachable from `start`.
    ///
    /// # Panics
    ///
    /// Panics if `start` or a referenced parser rule does not exist.
    #[must_use]
    pub fn new(grammar: &Grammar, start: &str) -> Self {
        let mut b = Self {
            terminals: Vec::new(),
            nonterminals: Vec::new(),
            productions: Vec::new(),
            by_lhs: Vec::new(),
            start: 0,
            nullable: Vec::new(),
            terminal_ids: HashMap::new(),
        };
        let mut ids: HashMap<String, u32> = HashMap::new();
        let mut queue = vec![start.to_owned()];
        ids.insert(start.to_owned(), b.nonterminal(start.to_owned()));
        while let Some(name) = queue.pop() {
            let rule = grammar
                .rule(&name)
                .unwrap_or_else(|| panic!("reference grammar has no rule `{name}`"));
            for r in rule.refs() {
                let parser_rule = r.starts_with(|c: char| c.is_ascii_lowercase());
                if parser_rule && !ids.contains_key(r) {
                    ids.insert(r.to_owned(), b.nonterminal(r.to_owned()));
                    queue.push(r.to_owned());
                }
            }
            b.alternatives(ids[&name], &rule.body, &ids);
        }
        b.compute_nullable();
        b
    }

    fn nonterminal(&mut self, name: String) -> u32 {
        self.nonterminals.push(name);
        self.by_lhs.push(Vec::new());
        u32::try_from(self.nonterminals.len() - 1).expect("grammar fits u32")
    }

    fn terminal(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.terminal_ids.get(name) {
            return id;
        }
        let id = u32::try_from(self.terminals.len()).expect("grammar fits u32");
        self.terminals.push(name.to_owned());
        self.terminal_ids.insert(name.to_owned(), id);
        id
    }

    fn production(&mut self, lhs: u32, rhs: Vec<Sym>) {
        let id = u32::try_from(self.productions.len()).expect("grammar fits u32");
        self.productions.push(Production { lhs, rhs });
        self.by_lhs[lhs as usize].push(id);
    }

    fn alternatives(&mut self, lhs: u32, e: &Expr, ids: &HashMap<String, u32>) {
        let alts = match e {
            Expr::Alt(alts) => alts.as_slice(),
            one => std::slice::from_ref(one),
        };
        for alt in alts {
            let rhs = self.sequence(lhs, alt, ids);
            self.production(lhs, rhs);
        }
    }

    fn sequence(&mut self, owner: u32, e: &Expr, ids: &HashMap<String, u32>) -> Vec<Sym> {
        match e {
            Expr::Seq(items) => items
                .iter()
                .flat_map(|i| self.sequence(owner, i, ids))
                .collect(),
            Expr::Ref(n) if n == "EOF" => Vec::new(),
            Expr::Ref(n) => vec![match ids.get(n) {
                Some(&id) => Sym::N(id),
                None => Sym::T(self.terminal(n)),
            }],
            Expr::Alt(_) => {
                let h = self.helper(owner);
                self.alternatives(h, e, ids);
                vec![Sym::N(h)]
            }
            Expr::Opt(inner) => {
                let h = self.helper(owner);
                self.production(h, Vec::new());
                self.alternatives(h, inner, ids);
                vec![Sym::N(h)]
            }
            Expr::Star(inner, _) | Expr::Plus(inner) => {
                let h = self.helper(owner);
                let item = self.sequence(owner, inner, ids);
                let base = if matches!(e, Expr::Plus(_)) {
                    item.clone()
                } else {
                    Vec::new()
                };
                self.production(h, base);
                self.production(h, std::iter::once(Sym::N(h)).chain(item).collect());
                vec![Sym::N(h)]
            }
            Expr::Literal(_) | Expr::Class { .. } => {
                unreachable!("parser rules only reference tokens by name")
            }
        }
    }

    fn helper(&mut self, owner: u32) -> u32 {
        let name = format!("{}#{}", self.rule_name(owner), self.nonterminals.len());
        self.nonterminal(name)
    }

    /// Source rule a (possibly synthesised) nonterminal belongs to.
    #[must_use]
    pub fn rule_name(&self, nt: u32) -> &str {
        let name = &self.nonterminals[nt as usize];
        name.split_once('#').map_or(name.as_str(), |(rule, _)| rule)
    }

    fn compute_nullable(&mut self) {
        self.nullable = vec![false; self.nonterminals.len()];
        loop {
            let before = self.nullable.iter().filter(|n| **n).count();
            for p in &self.productions {
                if p.rhs
                    .iter()
                    .all(|s| matches!(s, Sym::N(n) if self.nullable[*n as usize]))
                {
                    self.nullable[p.lhs as usize] = true;
                }
            }
            if self.nullable.iter().filter(|n| **n).count() == before {
                return;
            }
        }
    }

    /// Run the recogniser over token names.
    #[must_use]
    pub fn recognise(&self, tokens: &[String]) -> Chart<'_> {
        let input: Vec<Option<u32>> = tokens
            .iter()
            .map(|t| self.terminal_ids.get(t).copied())
            .collect();
        let mut chart = Chart {
            bnf: self,
            input: input.clone(),
            completed: HashSet::new(),
        };
        // An item is (production, dot, origin).
        let mut sets: Vec<Vec<(u32, u32, u32)>> = vec![Vec::new(); input.len() + 1];
        let mut waiting: Vec<HashMap<u32, Vec<(u32, u32, u32)>>> =
            vec![HashMap::new(); input.len() + 1];
        sets[0].extend(self.by_lhs[self.start as usize].iter().map(|&p| (p, 0, 0)));
        for at in 0..=input.len() {
            let here = u32::try_from(at).expect("input fits u32");
            let mut seen: HashSet<(u32, u32, u32)> = sets[at].iter().copied().collect();
            let mut i = 0;
            while i < sets[at].len() {
                let (prod, dot, origin) = sets[at][i];
                i += 1;
                let p = &self.productions[prod as usize];
                let mut add = |set: &mut Vec<_>, item| {
                    if seen.insert(item) {
                        set.push(item);
                    }
                };
                match p.rhs.get(dot as usize) {
                    Some(Sym::T(t)) => {
                        if input.get(at) == Some(&Some(*t)) {
                            sets[at + 1].push((prod, dot + 1, origin));
                        }
                    }
                    Some(Sym::N(n)) => {
                        waiting[at].entry(*n).or_default().push((prod, dot, origin));
                        for &q in &self.by_lhs[*n as usize] {
                            add(&mut sets[at], (q, 0, here));
                        }
                        if self.nullable[*n as usize] {
                            add(&mut sets[at], (prod, dot + 1, origin));
                        }
                    }
                    None => {
                        chart.completed.insert((prod, origin, here));
                        let parents = waiting[origin as usize]
                            .get(&p.lhs)
                            .cloned()
                            .unwrap_or_default();
                        for (q, d, o) in parents {
                            add(&mut sets[at], (q, d + 1, o));
                        }
                    }
                }
            }
        }
        chart
    }
}

/// Result of a recognition run.
#[derive(Debug)]
pub struct Chart<'g> {
    bnf: &'g Bnf,
    input: Vec<Option<u32>>,
    /// (production, start, end) of every completed item.
    completed: HashSet<(u32, u32, u32)>,
}

impl<'g> Chart<'g> {
    /// Whether the whole input derives from the start symbol.
    #[must_use]
    pub fn accepted(&self) -> bool {
        let end = u32::try_from(self.input.len()).expect("input fits u32");
        self.bnf.by_lhs[self.bnf.start as usize]
            .iter()
            .any(|&p| self.completed.contains(&(p, 0, end)))
    }

    /// Names of the grammar rules that take part in some full parse.
    #[must_use]
    pub fn rules_used(&self) -> BTreeSet<&'g str> {
        let end = u32::try_from(self.input.len()).expect("input fits u32");
        let mut walk = Walk {
            chart: self,
            spans: HashSet::new(),
            fits: HashMap::new(),
        };
        walk.visit(self.bnf.start, 0, end);
        walk.spans
            .iter()
            .map(|&(nt, _, _)| self.bnf.rule_name(nt))
            .collect()
    }
}

/// Top-down walk of the chart that keeps only items on a complete parse.
struct Walk<'c, 'g> {
    chart: &'c Chart<'g>,
    spans: HashSet<(u32, u32, u32)>,
    fits: HashMap<(u32, u32, u32, u32), bool>,
}

impl Walk<'_, '_> {
    fn visit(&mut self, nt: u32, start: u32, end: u32) {
        if !self.spans.insert((nt, start, end)) {
            return;
        }
        for &p in &self.chart.bnf.by_lhs[nt as usize] {
            if self.chart.completed.contains(&(p, start, end)) {
                self.children(p, 0, start, end);
            }
        }
    }

    fn children(&mut self, prod: u32, dot: u32, start: u32, end: u32) {
        let rhs = &self.chart.bnf.productions[prod as usize].rhs;
        match rhs.get(dot as usize).copied() {
            None => {}
            Some(Sym::T(_)) => self.children(prod, dot + 1, start + 1, end),
            Some(Sym::N(n)) => {
                for mid in start..=end {
                    if self.derives(n, start, mid) && self.fits(prod, dot + 1, mid, end) {
                        self.visit(n, start, mid);
                        self.children(prod, dot + 1, mid, end);
                    }
                }
            }
        }
    }

    fn derives(&self, nt: u32, start: u32, end: u32) -> bool {
        self.chart.bnf.by_lhs[nt as usize]
            .iter()
            .any(|&p| self.chart.completed.contains(&(p, start, end)))
    }

    /// Whether `rhs[dot..]` of `prod` can span `start..end`.
    fn fits(&mut self, prod: u32, dot: u32, start: u32, end: u32) -> bool {
        if start > end {
            return false;
        }
        if let Some(&hit) = self.fits.get(&(prod, dot, start, end)) {
            return hit;
        }
        let rhs = &self.chart.bnf.productions[prod as usize].rhs;
        let ok = match rhs.get(dot as usize).copied() {
            None => start == end,
            Some(Sym::T(t)) => {
                self.chart.input.get(start as usize) == Some(&Some(t))
                    && self.fits(prod, dot + 1, start + 1, end)
            }
            Some(Sym::N(n)) => (start..=end)
                .any(|mid| self.derives(n, start, mid) && self.fits(prod, dot + 1, mid, end)),
        };
        self.fits.insert((prod, dot, start, end), ok);
        ok
    }
}
