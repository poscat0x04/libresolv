use serde::{Deserialize, Serialize};
use serde_json::{from_str, to_string};
use z3::ast::{Bool, BV};
use z3::{Optimize, Params, SatResult};

pub type Ver = u32;
pub type PId = u32;

// version of ith package is p[i]
pub type Plan = Vec<Ver>;

#[derive(Eq, PartialEq, Debug, Clone)]
pub enum Range {
    Interval { lower: Ver, upper: Ver },
    Point(Ver),
}

#[derive(Eq, PartialEq, Debug, Clone)]
pub struct Req {
    pub pid: PId,
    pub rngs: Vec<Range>,
}

impl Req {
    fn to_bool(&self) -> Bool {
        let dep_ver_var = BV::new_const(self.pid, 32);
        let mut or_bexps = Vec::new();
        for range in &self.rngs {
            match range {
                Range::Interval { lower, upper } => or_bexps.push(Bool::and(&[
                    dep_ver_var.bvule(BV::from_u64(*upper as u64, 32)),
                    dep_ver_var.bvuge(BV::from_u64(*lower as u64, 32)),
                ])),
                Range::Point(v) => or_bexps.push(dep_ver_var.eq(BV::from_u64(*v as u64, 32))),
            }
        }
        Bool::or(&or_bexps)
    }
}

#[derive(Eq, PartialEq, Debug, Clone)]
pub struct ReqSet {
    pub deps: Vec<Req>,
    pub confs: Vec<Req>,
}

type VerPkg = ReqSet;

#[derive(Eq, PartialEq, Debug, Clone)]
pub struct Pkg {
    pub ver_pkgs: Vec<VerPkg>,
}

impl Pkg {
    pub fn ver_max(&self) -> Ver {
        self.ver_pkgs.len() as Ver
    }
}

#[derive(Eq, PartialEq, Debug, Clone)]
pub struct Repo {
    pub pkgs: Vec<Pkg>,
}

#[derive(Eq, PartialEq, Debug, Clone)]
pub enum Res {
    Sat(Plan),
    Unsat(Vec<Assumption>),
}

impl Repo {
    pub fn solve(&self, req_set: &ReqSet) -> Option<Res> {
        let solver = Optimize::new();

        let mut params = Params::new();
        params.set_bool("unsat_core", true);
        params.set_bool("parallel.enable", true);
        params.set_bool("sat.core.minimize", true);
        params.set_bool("smt.core.minimize", true);
        solver.set_params(&params);

        for (pkg, pid) in self.pkgs.iter().zip(0u32..) {
            let pkg_ver_var = BV::new_const(pid, 32);

            for (ver_pkg, pkg_ver) in pkg.ver_pkgs.iter().zip(1u32..) {
                for (dep, i) in ver_pkg.deps.iter().zip(0..) {
                    let assumption = Assumption::VerPkgDep {
                        pid,
                        ver: pkg_ver,
                        dep_num: i,
                    };
                    solver.assert_and_track(
                        &pkg_ver_var
                            .eq(BV::from_u64(pkg_ver as u64, 32))
                            .implies(dep.to_bool()),
                        &assumption.to_bool(),
                    )
                }

                for (conf, i) in ver_pkg.confs.iter().zip(0..) {
                    let assumption = Assumption::VerPkgConf {
                        pid,
                        ver: pkg_ver,
                        conf_num: i,
                    };
                    solver.assert_and_track(
                        &pkg_ver_var
                            .eq(BV::from_u64(pkg_ver as u64, 32))
                            .implies(conf.to_bool().not()),
                        &assumption.to_bool(),
                    )
                }
            }

            let assumption = Assumption::PkgVerBound { pid };
            solver.assert_and_track(
                &pkg_ver_var.bvule(BV::from_u64(pkg.ver_pkgs.len() as u64, 32)),
                &assumption.to_bool(),
            )
        }

        for (dep, i) in req_set.deps.iter().zip(0..) {
            let assumption = Assumption::TopDep { dep_num: i };
            solver.assert_and_track(&dep.to_bool(), &assumption.to_bool());
        }

        for (conf, i) in req_set.confs.iter().zip(0..) {
            let assumption = Assumption::TopConf { conf_num: i };
            solver.assert_and_track(&conf.to_bool().not(), &assumption.to_bool())
        }

        let mut min_expr = BV::from_u64(0, 32);

        for pid in 0..self.pkgs.len() {
            let var = BV::new_const(pid as u32, 32);
            let one = BV::from_u64(1, 32);
            let zero = BV::from_u64(0, 32);
            min_expr = min_expr.bvadd(var.bvuge(one).ite(&BV::from_u64(1, 32), &zero))
        }

        // minimize the amount of packages installed
        solver.minimize(&min_expr);

        // after that maximize the version numbers of installed packages
        for pid in 0..self.pkgs.len() {
            solver.maximize(&BV::new_const(pid as u32, 32));
        }

        match solver.check(&[]) {
            SatResult::Unsat => {
                let core = solver.get_unsat_core();
                let assumptions = core.iter().map(|b| Assumption::from_bool(b)).collect();
                Some(Res::Unsat(assumptions))
            }
            SatResult::Unknown => None,
            SatResult::Sat => {
                let model = solver.get_model().expect("failed to extract model");
                let mut plan: Plan = Vec::new();
                for pid in 0..self.pkgs.len() {
                    let var = BV::new_const(pid as u32, 32);
                    let val = model
                        .get_const_interp(&var)
                        .expect("failed to interp")
                        .as_u64()
                        .expect("failed to convert to u64") as u32;
                    plan.push(val);
                }
                Some(Res::Sat(plan))
            }
        }
    }
}

#[derive(Eq, PartialEq, Debug, Clone, Serialize, Deserialize)]
pub enum Assumption {
    #[serde(rename = "1")]
    VerPkgDep {
        #[serde(rename = "1")]
        pid: PId,
        #[serde(rename = "2")]
        ver: Ver,
        #[serde(rename = "3")]
        dep_num: u32,
    },
    #[serde(rename = "2")]
    VerPkgConf {
        #[serde(rename = "1")]
        pid: PId,
        #[serde(rename = "2")]
        ver: Ver,
        #[serde(rename = "3")]
        conf_num: u32,
    },
    #[serde(rename = "3")]
    PkgVerBound {
        #[serde(rename = "1")]
        pid: PId,
    },
    #[serde(rename = "4")]
    TopDep {
        #[serde(rename = "1")]
        dep_num: u32,
    },
    #[serde(rename = "5")]
    TopConf {
        #[serde(rename = "1")]
        conf_num: u32,
    },
}

impl Assumption {
    fn to_bool(&self) -> Bool {
        let s = to_string(self).unwrap();
        Bool::new_const(s)
    }

    fn from_bool(b: &Bool) -> Self {
        let s = &b.to_string();
        // So hacky...
        // TODO: rewrite using BTreeMap
        from_str(&b.to_string()[1..s.len() - 1]).unwrap()
    }
}

#[cfg(test)]
mod test {
    use crate::{Assumption, Pkg, Range, Repo, Req, ReqSet, Res};

    impl ReqSet {
        pub fn empty() -> Self {
            Self {
                deps: vec![],
                confs: vec![],
            }
        }

        pub fn from_deps(deps: Vec<Req>) -> Self {
            Self {
                deps,
                confs: vec![],
            }
        }
    }

    #[test]
    fn simple_correctness_test() {
        let repo = Repo {
            pkgs: vec![
                Pkg {
                    ver_pkgs: vec![ReqSet::empty(); 3],
                },
                Pkg {
                    ver_pkgs: vec![
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Point(1)],
                        }]),
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Interval { lower: 1, upper: 2 }],
                        }]),
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Point(3)],
                        }]),
                    ],
                },
                Pkg {
                    ver_pkgs: vec![
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Point(1)],
                        }]),
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Point(2)],
                        }]),
                        ReqSet::from_deps(vec![Req {
                            pid: 0,
                            rngs: vec![Range::Interval { lower: 2, upper: 3 }],
                        }]),
                    ],
                },
                Pkg {
                    ver_pkgs: vec![ReqSet::empty(); 3],
                },
            ],
        };
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(1)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(1)],
                }
            ])),
            Some(Res::Sat(vec![1, 1, 1, 0]))
        );
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(2)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(1)],
                }
            ])),
            Some(Res::Sat(vec![1, 2, 1, 0]))
        );
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(2)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(2)],
                }
            ])),
            Some(Res::Sat(vec![2, 2, 2, 0]))
        );
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(3)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(2)],
                }
            ])),
            Some(Res::Unsat(vec![
                Assumption::TopDep { dep_num: 1 },
                Assumption::VerPkgDep {
                    pid: 1,
                    ver: 3,
                    dep_num: 0
                },
                Assumption::TopDep { dep_num: 0 },
                Assumption::VerPkgDep {
                    pid: 2,
                    ver: 2,
                    dep_num: 0
                }
            ]))
        );
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(2)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(3)],
                }
            ])),
            Some(Res::Sat(vec![2, 2, 3, 0]))
        );
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(3)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(3)],
                }
            ])),
            Some(Res::Sat(vec![3, 3, 3, 0]))
        );
        // optimality
        assert_eq!(
            repo.solve(&ReqSet::from_deps(vec![
                Req {
                    pid: 1,
                    rngs: vec![Range::Point(3)],
                },
                Req {
                    pid: 2,
                    rngs: vec![Range::Point(3)],
                },
                Req {
                    pid: 3,
                    rngs: vec![Range::Interval { lower: 1, upper: 2 }]
                }
            ])),
            Some(Res::Sat(vec![3, 3, 3, 2]))
        );
    }
}
