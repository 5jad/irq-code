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

## تحديث 2026-12-22

- `stacker` (MIT/Apache-2.0، من مشروع rust-lang، وتسحب `psm` و`cc`) في `irq-interp` خارج wasm: يكبّر الـstack عند الحاجة في كل استدعاء IRQ، فالـrecursion العميقة تنتهي بـtrap `StepLimit` بدل stack overflow يوقف العملية كلها (خادم أو اختبار). البديل (حد عمق صغير) كان يكسر برامج صحيحة.
- `rlimit` (MIT) في `irq` على Unix فقط: `irq mcp` يحدد وقت CPU (وعلى Linux الذاكرة) العملية الفرعية اللي تشغّل كود الوكيل، حتى لا تقدر قنبلة ذاكرة توقف الخادم. بدونها نحتاج `unsafe` لـ`setrlimit`.
- `#![forbid(unsafe_code)]` باقٍ في كل crates `irq-*`؛ الـunsafe داخل هاتين المكتبتين فقط.
