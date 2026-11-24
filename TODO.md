# خارطة IRQ — المراحل المعدّلة

**آخر تحديث:** 2026-11-24. هذه الخارطة تحل محل `TODO.md` و`TODO2.md` السابقين. النسخ القديمة محفوظة في git history قبل commit هذه الدفعة.

## لماذا تغيّر الترتيب

الخارطة السابقة كانت تتقدم طبقة طبقة (lexer كامل، ثم parser كامل، ثم وحدات...) بينما **الفرضية الأساسية غير مثبتة**: هل يكتب نموذج AI كوداً أصح بلغة IRQ مما يكتبه بلغة معروفة؟ هذا السؤال مهم لأن الأبحاث تُظهر أن النماذج تنجح بنسبة 0–1% فقط في اللغات التي لم ترها في التدريب (انظر `docs/ai-code-risk-research.md` §التحديث). لذلك صار الترتيب:

1. اجعل الميزات المميزة حقيقية: الأخطاء الصريحة والعقود.
2. قِس الفرضية بـbenchmark قبل أي توسعة كبيرة.
3. قرر بناءً على الأرقام: نكمل اللغة، أو نحولها إلى طبقة تحقق فوق Rust.

**القاعدة:** `[x]` تعني منفذ ومختبر. `[ ]` تعني غير منفذ أو منفذ جزئياً (والجزء المنجز مكتوب). المراحل من F فما بعد **مشروطة ببوابة المرحلة C**.

---

## المرحلة A — أساس المترجم ✅

- [x] Rust workspace: lexer, parser, AST, checker, HIR, Rust backend, diagnostics, project loader, CLI.
- [x] تشخيصات JSON برموز ثابتة وJSON Schema، وSourceMap بإزاحات UTF-8.
- [x] أنواع `i32/i64/u32/u64/bool/str/()`، `let`/`let mut`، `if/else`، `while`، استدعاءات محلية، checked arithmetic.
- [x] فحص الثوابت (المجال والقسمة على صفر)، وfuzz-smoke حتمي للـlexer/parser.
- [x] `check`, `check-project`, `emit-rust`, `build`, `fmt` محافظ.
- [ ] نجاح CI البعيد على Linux/Windows/macOS. مُعلّق منذ 0.1: jobs تنتهي قبل بدء runner (`runner_id=0`)، ويحتاج فحصاً من إعدادات GitHub Actions في المستودع.

## المرحلة B — نموذج الأخطاء والعقود (IRQ 0.2) ✅

التفاصيل المعيارية في [`docs/irq-0.2-changes.md`](docs/irq-0.2-changes.md).

- [x] `-> T | err(A, B)` بأسماء أخطاء يعرّفها المستخدم. `return ok(..)` و`return err(..)` إلزاميان في الدوال القابلة للفشل.
- [x] `try` مع فحص أن أخطاء الدالة الحالية تشمل أخطاء المستدعى. `match` بفرعي `ok`/`err` إلزاميين، وإعادة رفع `err(e)`.
- [x] رفض استخدام نتيجة قابلة للفشل كقيمة دون `try`/`match`.
- [x] نموذج trap/error: العمليات العادية trap، و`checked_add/sub/mul/div/rem` لاسترداد `Overflow`/`DivisionByZero`.
- [x] `requires`/`ensures` يُفحص نوعهما ويُفرضان وقت التشغيل (`ContractViolation`). `ensures` لا يُقيَّم على مسار الخطأ.
- [x] أقسام التوقيع اختيارية ما عدا `body:`، مع رفض الأسطر المجهولة قبل `body:`.
- [x] Rust backend يقرأ من typed HIR بدل AST، مع فصل أسماء المستخدم عن متغيرات المترجم المؤقتة. أصلح هذا خطأ تصادم موجوداً منذ 0.1: متغير مستخدم اسمه `l` أو `r` كان يُفسد الحساب.
- [x] اختبارات end-to-end تترجم الكود المولّد وتشغّله: نتائج، `try`، `match`، دوال مدمجة، عقود، وتصادم الأسماء.
- [x] `irq run` يشغّل دالة ويطبع النتيجة JSON. `irq prompt` يطبع دليل النماذج.

## المرحلة C — إثبات الفرضية (benchmark) ⏳ **الأولوية الحالية**

- [x] `bench/tasks.json`: 35 مهمة و260 اختباراً تركز على الحالات الحدّية. القيم المتوقعة تحسبها oracles في `bench/build_tasks.py`.
- [x] حلول مرجعية مستقلة بـIRQ وPython وRust، وكلها تنجح 260/260. هذا يثبت صحة المهام والـharness في اللغات الثلاث.
- [x] `bench/run.py`: مقيِّم بلا تبعيات، يشغّل كل اختبار في عملية مستقلة مع timeout.
- [x] `bench/generate.py`: توليد بـClaude مع حلقة إصلاح تعتمد على **المترجم فقط** (لا تكشف الاختبارات)، وتسجيل tokens والمحاولات والـfallback. يحتوي وضع `--mock` للتحقق دون API.
- [ ] **تشغيل فعلي** على نموذجين على الأقل (مثل Claude Opus 5.5 وHaiku 5.5)، وعلى مستويين من effort. يحتاج `ANTHROPIC_API_KEY`. **مؤجل بقرار صاحب المشروع (2026-11-24)، والعمل مستمر على D وF دون انتظار البوابة.**
- [ ] تقرير baseline منشور في `bench/results/`: compile rate، نسبة الحلول الصحيحة بالكامل، الصحة من أول محاولة، عدد دورات الإصلاح، tokens، وتحليل يدوي لعينة من الأخطاء.
- [x] إضافة 8 مهام قوائم ونصوص (المجموع 35 مهمة و260 اختباراً)، وحلول مرجعية بثلاث لغات كلها 260/260.
- [ ] توسيع المهام إلى ~100.

**بوابة القرار (تُكتب نتيجتها هنا):**
- **نكمل اللغة** إذا كانت IRQ بعد حلقة الإصلاح ≥ Python وRust في «صحيح بالكامل»، وأفضل بوضوح في فئة الحالات الحدّية (overflow، أخطاء معلنة)، بكلفة tokens مقبولة.
- **نغيّر الاتجاه** إذا كانت أسوأ: نحتفظ بالتشخيصات والعقود وحلقة الإصلاح ونطبقها على subset من Rust أو كأداة تحقق، بدل لغة كاملة.

## المرحلة D — قابلية التوليد بالنماذج

- [x] دليل مضغوط للنماذج `docs/llm/irq-llm-guide.md`، والمثال الكامل فيه يمر عبر `irq check` و`irq run`.
- [ ] grammar بصيغة GBNF/Lark لـconstrained decoding، مع اختبار يثبت أن كل الحلول المرجعية تطابقها. لم يُنفذ: لا يوجد في البيئة parser لـGBNF للتحقق، ولن ننشر grammar غير مختبرة.
- [x] أخطاء الفاحص تشير إلى سطر الجملة المسببة لا سطر الدالة (`CheckError.line`، واختبار CLI `type_error_label_points_at_the_offending_statement_line`).
- [ ] عمود دقيق داخل السطر لأخطاء الفاحص (يتطلب spans لعقد AST، أي المرحلة E).
- [ ] حقل `fixes` آلي للحالات الواضحة: `let` بدل `let mut`، إضافة `try`، إضافة خطأ إلى `err(...)`.
- [ ] نموذج أولي لـtype-constrained decoding (Mündler et al., PLDI 2025) على نموذج مفتوح.
- [ ] corpus أمثلة few-shot، وقياس أثره في المرحلة C.

## المرحلة E — Parser مبني على tokens

- [ ] استبدال الـparser السطري (قص نصوص) بـrecursive descent على tokens، مع الإبقاء على اختبارات التوافق الحالية.
- [ ] spans لكل عقدة AST.
- [ ] استرداد من الأخطاء وعرض عدة أخطاء مستقلة في الدورة الواحدة.
- [ ] fuzz مستمر (cargo-fuzz) بدل smoke الحتمي.

## المرحلة F — بيئة العمل (مشروطة بالبوابة C)

مستخرجة من مشكلات ظهرت فعلاً أثناء كتابة الحلول المرجعية (`docs/irq-0.2-changes.md` §7):

- [x] `if` بلا `else`، و`else if` (IRQ 0.3).
- [x] تحويلات صريحة `to_i32/to_i64/to_u32/to_u64`: بدون خسارة استدعاء عادي، وغيره يفشل بـ`Overflow` (IRQ 0.3).
- [x] `break` داخل `while` فقط، وآخر جملة في كتلته (IRQ 0.3).
- [x] `list<T>` بدلالة القيمة، و`for x in xs:`، و`len/push/get/set` مع تعديل في المكان للأنماط الذاتية (IRQ 0.4).
- [x] نصوص: `len`, `split`, `char_at`, `code_at`, `slice`, `to_str`, `parse_i64`، و`+` للدمج (IRQ 0.4).
- [ ] إثبات الحدود ساكناً لـ`get`/`set` داخل `while i < len(xs)`، لإزالة `match` غير الضروري (ظهر في `sort_list`).
- [ ] `continue`، وقوائم متداخلة، وmaps، بعد قياس الحاجة.
- [ ] `Result<T,E>` كنوع محلي، إذا أثبت الـbenchmark الحاجة إليه.
- [ ] `struct`/`enum` بسيطة مع `match` شامل.

## المرحلة G — الوحدات والمشاريع

- [x] تحميل `irq.toml` محدود و`check-project` يفحص كل وحدة على حدة.
- [ ] `use`، رسم وحدات حتمي، حل أسماء عابر للملفات، `pub`/خصوصية، كشف الدورات.
- [ ] صيغة مشروع مستقرة وقفل تبعيات.

## المرحلة H — الآثار والقدرات وIO

- [ ] threat model مكتوب (الأصول، الخصوم، حدود الثقة).
- [ ] IO عبر handles صريحة يمررها host، مع تحليل آثار ساكن عابر للدوال.
- [ ] إنفاذ وقت تشغيل/OS واختبارات traversal/symlink/TOCTOU وحدود موارد، **قبل** أي ادعاء عزل.

## المرحلة I — التحقق الساكن من العقود

- [ ] منطق عقود مدعوم ومعرّف، ونتيجة ثلاثية `proven`/`refuted`/`unknown`.
- [ ] تكامل SMT (Z3/CVC5) للحساب الصحيح المحدود، مع `old(x)`.
- [ ] المقارنة مع Dafny/Verus على مهام مشتركة. Dafny تصل إلى ~82% في vericoding، فهذا هو المعيار.

## المرحلة J — أدوات المطور

- [ ] formatter كامل (إعادة صياغة التعابير) مع اختبارات idempotence.
- [ ] LSP: تشخيصات، تعريف، hover.
- [ ] توزيع binaries وbackend أصلي (Cranelift) بعد استقرار HIR.

## المرحلة K — الأمن والجودة قبل الإنتاج

- [ ] static analysis على المترجم والـbackend، ومراجعة تبعيات.
- [ ] اختبارات adversarial للـbackend: لا يُنتج كود Rust ينحرف عن دلالة IRQ.
- [ ] سياسة إصدار وأمان وإبلاغ عن الثغرات.

## المرحلة L — إصدار 1.0

- [ ] مواصفة مجمدة، توافق رجعي، وbenchmark منشور قابل لإعادة الإنتاج.

---

## سجل الدفعات

| التاريخ | الدفعة | الدليل | ملاحظة |
|---|---|---|---|
| 2026-11-21 | loader أولي و`check-project` | `irq-project` tests؛ commit `0174d6d` | فحص كل وحدة مستقلة؛ لا cross-module resolution |
| 2026-11-21 | دعم unit `()` | workspace test/clippy/fmt | parameter/local/return end-to-end |
| 2026-11-21 | lexer/parser conformance وCRLF وspans وfuzz-smoke | `ebnf_conformance`، اختبارات lexer/parser | لا يغلق parser المعياري |
| 2026-11-23 | **IRQ 0.2:** نتائج صريحة، عقود وقت تشغيل، backend من HIR، `run`/`prompt` | `cargo test --workspace` (كل الاختبارات)، clippy `-D warnings`، `tests/end_to_end.rs`، `tests/results_and_contracts.rs` | إصلاح خطأ تصادم أسماء في backend |
| 2026-11-24 | **IRQ 0.4:** `list<T>`، `for`، دوال القوائم والنصوص، `+` للنصوص، تعديل في المكان | end-to-end `lists_and_strings_run_end_to_end` و`for_loops_iterate_a_snapshot_and_support_break`، اختبارات الفاحص، benchmark 35 مهمة 260/260 بثلاث لغات | إصلاح: استنتاج نوع literal القائمة في المقارنات، وهروب Unicode في الـharness |
| 2026-11-24 | **IRQ 0.3:** `else if`، `else` اختياري، `break`، تحويلات صريحة، سطر الخطأ الدقيق | `tests/control_and_conversions.rs`، end-to-end `else_if_optional_else_break_and_conversions_run_end_to_end`، الحلول المرجعية 203/203 بلا جمل حشو | الـbenchmark الحقيقي ما زال مؤجلاً |
| 2026-11-23 | **benchmark:** 27 مهمة، 203 اختبار، حلول مرجعية بثلاث لغات، مولّد ومقيّم | `bench/run.py` 203/203 لكل لغة؛ `bench/generate.py --mock` | التشغيل على نموذج حقيقي معلّق لغياب API key |

## آلية التحديث

1. حدّث البنود التي تغيّرت فعلياً فقط، مع اختبار pass/fail لكل ميزة.
2. شغّل `cargo test --workspace` و`cargo clippy --workspace --all-targets -- -D warnings` و`cargo fmt --all -- --check` و`python3 bench/run.py --lang irq --solutions bench/reference/irq`.
3. أضف سطراً لسجل الدفعات مع الدليل.
