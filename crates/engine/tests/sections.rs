use clade_engine::sections::{Kind, derive, validate};

#[test]
fn original_positions_include_crlf_setext_fences_and_skipped_levels() {
    let md = "序\r\n## 导出\r\n内容\r\n````\r\n# ignored\r\n````\r\n> # quoted\r\n\r\n- # list\r\n\r\n#### 🦀\n\tvalue\n\nNext\n====\nEOF";
    let out = derive(md, None, None).unwrap();
    let s = &out.sections;
    assert_eq!(s.len(), 4, "{s:?}");
    assert_eq!(
        (s[1].start, s[1].body, s[1].subtree_end),
        (5, 16, s[3].start)
    );
    assert_eq!(s[2].parent.as_deref(), Some("s1"));
    assert_eq!(out.path(&s[2]), ["导出", "🦀"]);
    assert_eq!(&md[s[3].body..], "EOF");
    assert_eq!(
        s.iter().map(|x| &md[x.start..x.end]).collect::<String>(),
        md
    );
    assert_eq!(derive("plain", None, None).unwrap().sections[0].sid, "s0");
}

#[test]
fn rename_is_local_but_duplicate_swap_and_reinsertion_are_not_identity() {
    let old = "# Alpha\ntext for rename\n# B\n1\n# B\n2\n# C\nend";
    let a = derive(old, None, None).unwrap();
    let changed = "# Beta\ntext for rename\n# B\n2\n# B\n1\n";
    let b = derive(changed, Some((old, &a)), None).unwrap();
    assert_eq!(b.sections[1].sid, "s1");
    assert_eq!(b.retired, ["s2", "s3", "s4"]);
    assert_eq!(b.sections[2].via, "ambiguous");
    let c = derive(old, Some((changed, &b)), None).unwrap();
    assert!(c.find("s4").is_err());
    assert_eq!(derive(changed, Some((old, &a)), None).unwrap(), b);
    let tied = "# X\ntext for rename\n# Y\ntext for rename\n";
    assert!(
        derive(tied, Some((old, &a)), None)
            .unwrap()
            .find("s1")
            .is_err()
    );
}

#[test]
fn body_only_rejects_accidental_structure_change() {
    let md = "# A\ntext\n## B\nbody";
    let old = derive(md, None, None).unwrap();
    for new in ["```", "# injected", "text\n## B\nextra"] {
        assert_eq!(
            derive(&md.replace("text", new), Some((md, &old)), Some("s1")),
            Err("structure_changed")
        );
    }
    let next = derive(&md.replace("text", "new"), Some((md, &old)), Some("s1")).unwrap();
    assert_eq!(next.sections[2].sid, "s2");
}

#[test]
fn structured_rules_reject_missing_criteria_or_cycles() {
    let check = |text: &str| validate(Kind::Plan, &derive(text, None, None).unwrap(), text);
    let plan = "## 任务\nT1: -\nT2: T1\n## 验收\nA1 T1: compile => success\nA2 T2: run => banner";
    check(plan).unwrap();
    assert_eq!(check(&plan.replace("T1: -", "T1: T2")), Err("invalid_task"));
    assert_eq!(check(&plan.replace("A2 T2", "A2 T1")), Err("missing_check"));
    let md = "# 非目标\nx\n# 替代方案\ny\n```\n# 风险\nz\n```";
    assert!(validate(Kind::Rfc, &derive(md, None, None).unwrap(), md).is_err());
}

#[test]
fn ambiguous_siblings_compete_even_if_they_cannot_inherit() {
    let before = "# A\nsame text\n";
    let prior = derive(before, None, None).unwrap();
    let next = derive(
        "# X\nsame text\n# Y\nsame text\n# Y\nsame text\n",
        Some((before, &prior)),
        None,
    )
    .unwrap();
    assert!(next.find("s1").is_err());
}
