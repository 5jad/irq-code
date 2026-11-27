# سياسة Rust وDependencies

## MSRV

الحد الأدنى المدعوم (MSRV) هو **Rust 1.88.0**، وهو مثبت في `rust-toolchain.toml` ومعلن في `[workspace.package].rust-version`. يجب أن تمر جميع crates على MSRV المعلن؛ CI يستخدم الإصدار نفسه على Linux وWindows وmacOS. لا تُرفع النسخة إلا بقرار موثق وتحديث CI والـlockfile.

## التبعيات

تُفضّل مكتبات Rust القياسية ويُحافظ على صفر dependencies تشغيلية للكومبايلر وأداة CLI. الاعتماد الخارجي الحالي الوحيد هو `serde_json` للاختبارات كي تُحلل JSON فعلياً؛ لا يدخل في dependencies العادية لأي crate. أي dependency تشغيلية جديدة تحتاج مبرراً موثقاً ومراجعة ترخيص/نشاط/ثغرات، وفحص تأثيرها على MSRV وسطح الهجوم. يجب إبقاء `Cargo.lock` متتبّعاً واستخدام `--locked` في CI. لا تُقبل تحديثات dependency تلقائية دون مراجعة الاختبارات وسياسة الترخيص.

## بوابة التحديث

قبل merge: `cargo fmt --all -- --check`, `cargo test --locked --workspace`, و`cargo clippy --locked --workspace --all-targets -- -D warnings` على مصفوفة الأنظمة. أدوات fuzz ذات dependencies إضافية، إن أضيفت، توضع في workspace منفصل ولا تدخل build المنتج.

## تحديث 2026-11-27

- المترجم (كل crates `irq-*`) بلا تبعيات وقت تشغيل، و`#![forbid(unsafe_code)]` في كل crate.
- `serde_json` تبعية تطوير للاختبارات فقط.
- أدوات خارجية تُستدعى كعمليات منفصلة ولا تُربط: `rustc` (backend)، و`z3` (`irq verify`، اختيارية: غيابها يعطي `unknown`)، و`lark` في Python (اختبار الـgrammar فقط).
- الكود المولّد يستخدم `std` فقط. لذلك ما زال TOCTOU في IO فجوة معلنة (`docs/threat-model.md`).
