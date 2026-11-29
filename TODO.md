# خارطة IRQ — المراحل المعدّلة

**آخر تحديث:** 2026-11-25. هذه الخارطة تحل محل `TODO.md` و`TODO2.md` السابقين. النسخ القديمة محفوظة في git history قبل commit هذه الدفعة.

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
- [x] أُنشئت بيئة سحابية خاصة بالمشروع (`irq-code`) لحفظ المفتاح.
- [x] `generate.py` يدعم الآن `--few-shot N` و`--autofix` لقياس أثرهما.
- [ ] **تشغيل فعلي** على نموذجين على الأقل (مثل Claude Opus 5.5 وHaiku 5.5)، وعلى مستويين من effort. **محجوب:** مفاتيح Claude API لا تُحفظ كـnetwork secret، فيجب إضافة `ANTHROPIC_API_KEY` كمتغير بيئة في إعدادات بيئة `irq-code`، ثم فتح جلسة جديدة. الأوامر الجاهزة في `bench/README.md`.
- [ ] تقرير baseline منشور في `bench/results/`: compile rate، نسبة الحلول الصحيحة بالكامل، الصحة من أول محاولة، عدد دورات الإصلاح، tokens، وتحليل يدوي لعينة من الأخطاء.
- [x] إضافة 8 مهام قوائم ونصوص (المجموع 35 مهمة و260 اختباراً)، وحلول مرجعية بثلاث لغات كلها 260/260.
- [ ] توسيع المهام إلى ~100.

**بوابة القرار (تُكتب نتيجتها هنا):**
- **نكمل اللغة** إذا كانت IRQ بعد حلقة الإصلاح ≥ Python وRust في «صحيح بالكامل»، وأفضل بوضوح في فئة الحالات الحدّية (overflow، أخطاء معلنة)، بكلفة tokens مقبولة.
- **نغيّر الاتجاه** إذا كانت أسوأ: نحتفظ بالتشخيصات والعقود وحلقة الإصلاح ونطبقها على subset من Rust أو كأداة تحقق، بدل لغة كاملة.

## المرحلة D — قابلية التوليد بالنماذج

- [x] دليل مضغوط للنماذج `docs/llm/irq-llm-guide.md`، والمثال الكامل فيه يمر عبر `irq check` و`irq run`.
- [x] grammar بصيغة GBNF `docs/llm/irq.gbnf` لـconstrained decoding، يولّدها `tools/gen_gbnf.py`. يختبرها `tools/test_grammar.py` عبر Lark: تقبل كل الحلول المرجعية والأمثلة، وترفض 11 برنامجاً خاطئاً. وفي fuzz، كل برنامج يقبله المترجم تقبله الـgrammar (0 حالات فشل من أكثر من 1,700 mutant في تشغيلات عميقة). أصلح الاختبار خللين حقيقيين في الـgrammar قبل اعتمادها.
- [x] أخطاء الفاحص تشير إلى سطر الجملة المسببة لا سطر الدالة (`CheckError.line`، واختبار CLI `type_error_label_points_at_the_offending_statement_line`).
- [ ] عمود دقيق داخل السطر لأخطاء الفاحص (يتطلب spans لعقد AST، أي المرحلة E).
- [x] حقل `fixes` في التشخيصات (schema 1.1.0) للحالات الواضحة: `let mut`، إضافة `try`، إضافة خطأ إلى `err(...)`. و`irq fix` يطبقها ويعيد الفحص بعد كل إصلاح حتى ينجح الملف أو تنفد الإصلاحات.
- [ ] نموذج أولي لـtype-constrained decoding (Mündler et al., PLDI 2025) على نموذج مفتوح. **محجوب:** يحتاج نموذجاً مفتوحاً وGPU، وكلاهما غير متوفر في هذه البيئة. الـgrammar جاهزة كخطوة أولى (constraint نحوي).
- [x] few-shot: `generate.py --few-shot N` يضع N حلاً مرجعياً لمهام **أخرى** في الـprompt، باختيار حتمي.
- [ ] قياس أثر few-shot و`--autofix` (يتطلب تشغيل المرحلة C).

## المرحلة E — Parser مبني على tokens

- [x] parser مبني على tokens (`crates/irq-parser/src/structure.rs`) بدل قص النصوص. كل الاختبارات السابقة تنجح دون تعديل.
- [x] **اختبار تفاضلي** مع الـparser القديم (محفوظ في `legacy.rs` كـoracle للاختبارات فقط): ASTs متطابقة على كل البرامج، و0 اختلاف في القبول/الرفض على 6,000 mutant في CI. وفي تشغيلات عميقة: 220,000 mutant بسبع seeds مختلفة. الاختلاف الوحيد المقصود أن أسماء الأنواع المشوهة تُرفض الآن عند التحليل بدل الفاحص.
- [x] استرداد من الأخطاء: أخطاء مستقلة متعددة في الدورة الواحدة، دون أخطاء متسلسلة مثل «جسم فارغ» بسبب خطأ داخله.
- [x] spans للجمل: كل خطأ فاحص يحمل نطاق بايتات الجملة بالضبط (العمود والبداية والنهاية).
- [ ] spans لكل عقدة تعبير، كي يشير الخطأ إلى جزء التعبير المسبب. التعابير ما زالت بلا مواقع داخل الـAST.
- [ ] fuzz مستمر بـcargo-fuzz. يحتاج Rust nightly، وهو غير متاح في MSRV الحالي. الموجود fuzz حتمي وتفاضلي.

## المرحلة F — بيئة العمل (مشروطة بالبوابة C)

مستخرجة من مشكلات ظهرت فعلاً أثناء كتابة الحلول المرجعية (`docs/irq-0.2-changes.md` §7):

- [x] `if` بلا `else`، و`else if` (IRQ 0.3).
- [x] تحويلات صريحة `to_i32/to_i64/to_u32/to_u64`: بدون خسارة استدعاء عادي، وغيره يفشل بـ`Overflow` (IRQ 0.3).
- [x] `break` داخل `while` فقط، وآخر جملة في كتلته (IRQ 0.3).
- [x] `list<T>` بدلالة القيمة، و`for x in xs:`، و`len/push/get/set` مع تعديل في المكان للأنماط الذاتية (IRQ 0.4).
- [x] نصوص: `len`, `split`, `char_at`, `code_at`, `slice`, `to_str`, `parse_i64`، و`+` للدمج (IRQ 0.4).
- [x] إثبات الحدود ساكناً لـ`get`/`set` داخل `while i < len(xs)`، بتحليل محافظ مع 6 اختبارات لحالات يجب أن يسقط فيها الإثبات (IRQ 0.5).
- [x] `continue`، وقوائم متداخلة `list<list<T>>`، و`list<Struct>` (IRQ 0.5).
- [x] `struct` بدلالة القيمة: بناء بأسماء الحقول، قراءة وكتابة متداخلة، مساواة، رفض الاحتواء الذاتي المباشر (IRQ 0.5).
- [x] `enum` بقيم مرفقة مع `match` شامل بترتيب التعريف وبلا `_` (W0-L1، [`docs/spec.md` §13](docs/spec.md)).
- [x] `opt<T>` بـ`some(v)`/`none` يُقرأ بـ`match` فقط (W0-L3، [`docs/spec.md` §14](docs/spec.md)).
- [x] `map<K, V>` مرتبة بالمفتاح، و`lookup` يعطي `opt<V>` (W0-L2، [`docs/spec.md` §15](docs/spec.md)).
- [x] `encode_json` و`decode_json` (النوع من السياق، قراءة صارمة) (W0-L5، [`docs/spec.md` §16](docs/spec.md)).
- [x] برامج سطر الأوامر: قدرات `Stdout`/`Stderr`/`Stdin`/`Env`/`Clock`، والآثار قوائم موارد، و`main`، و`irq build --bin` (W1، [`docs/spec.md` §17](docs/spec.md)).
- [ ] `Result<T,E>` كنوع محلي، إذا أثبت الـbenchmark الحاجة إليه.

## المرحلة G — الوحدات والمشاريع

- [x] تحميل `irq.toml` محدود و`check-project` يفحص كل وحدة على حدة.
- [x] `use name` بعد سطر `mod`، ومراجع مؤهلة `m.f(...)` و`m.Type` و`m.Type(...)`. حل الأسماء عبر واجهات الوحدات (`irq_ast::interface`)، والأنواع فيها مؤهلة كي تحمل نفس المعنى في كل وحدة.
- [x] الخصوصية: `pub fn` و`pub struct` فقط مرئية. رسائل تميّز «خاص» عن «غير موجود» عن «ينقصه `use`». الدالة أو الـstruct العامة لا يجوز أن تكشف struct خاصاً.
- [x] كشف `use` المكرر، و`use` الذاتي، والوحدة المجهولة، ودورات الاستيراد (`import cycle: main -> math -> main`).
- [x] ترجمة المشروع كاملاً: كل وحدة تصبح `mod` في Rust، و`irq run-project <dir> <module> <fn>` و`irq emit-rust-project`. المثال `examples/project` (3 وحدات) يعمل end-to-end.
- [ ] aliases (`use x as y`)، واستيراد أسماء بعينها. مؤجل، والصيغة المؤهلة تكفي حالياً.
- [ ] صيغة مشروع مستقرة وقفل تبعيات خارجية. مؤجل، فلا توجد حزم خارجية بعد.

## المرحلة H — الآثار والقدرات وIO

- [x] threat model مكتوب: [`docs/threat-model.md`](docs/threat-model.md). يحدد الأصول والخصوم وحدود الثقة والآليات، والفجوات بأسمائها.
- [x] IO عبر قدرة `Dir` يمنحها المضيف فقط. لا سلطة محيطة. `subdir` للتضييق. لا تخزين للقدرة في struct أو list.
- [x] تحليل آثار ساكن عابر للدوال: `reads: fs`/`writes: fs` مفروضة على كل استدعاء، وتنتقل عبر الاستدعاءات والوحدات، والعقود بلا IO.
- [x] إنفاذ وقت التشغيل: فحص المسار مكوناً مكوناً، رفض الروابط الرمزية و`..` والمطلق و`\` وNUL، حد قراءة، وحد زمني للتشغيل. اختبارات عدائية تثبت عدم الوصول خارج الجذر قراءةً وكتابةً.
- [ ] إغلاق TOCTOU بـ`openat2(RESOLVE_BENEATH)` (يتطلب قرار تبعية `libc`).
- [ ] حدود ذاكرة وCPU (`setrlimit`)، وتشغيل داخل sandbox على مستوى نظام التشغيل.
- [ ] قدرة شبكة (`Net` محصورة بمضيفات). **غير مخطط قبل حل الفجوات أعلاه.**

## المرحلة I — التحقق الساكن من العقود

- [x] `irq verify` (crate `irq-verify`) بنتيجة ثلاثية: `proven`، و`refuted` مع مثال مضاد، و`unknown` مع السبب. ودالة بلا عقود تظهر `no_contracts`.
- [x] تكامل SMT عبر Z3 بنص SMT-LIB، بلا تبعيات Rust. حساب صحيح دقيق، وقسمة تقرّب نحو الصفر كما تعرّفها IRQ. التحقق modular: الاستدعاء يُستبدل بعقد المستدعى، و`requires` المستدعى يصبح التزاماً على المستدعي.
- [x] **الصدق في النتيجة:**
  - المعنى «صحة جزئية بالنسبة للـtraps»: المسار الذي يتوقف بـtrap لا يُطالب بشيء.
  - إن فشل الإثبات على مسار يمر باستدعاء مجرّد بعقده، فالنتيجة `unknown` («عقد المستدعى ضعيف») لا `refuted`.
  - الـshort-circuit لا يخفي حالة. وكل مثال مضاد يُعاد إنتاجه بتشغيل البرنامج فعلاً (اختبار `verify_counterexamples_reproduce_at_runtime`).
- [x] `old(x)` غير مطلوب: المعاملات غير قابلة للتغيير، فـ`old(x)` هو `x`.
- [ ] الحلقات: invariants مكتوبة (`invariant:`) وإثباتها. حالياً `unknown`.
- [ ] str/list/struct/الملفات/`match`/الاستدعاء بين الوحدات في الإثبات. حالياً `unknown`.
- [ ] المقارنة مع Dafny/Verus على مهام مشتركة. تحتاج تثبيتهما وتشغيل المرحلة C.

## المرحلة J — أدوات المطور

- [x] formatter كامل (`irq fmt`، `irq_parser::format_source`) يعيد تنسيق المسافات داخل كل سطر ويحفظ التعليقات. اختبارات تثبت أن المعنى لا يتغير وأن التنسيق idempotent، على كل البرامج و4,000 mutant (80,000 في تشغيلات عميقة).
- [x] LSP (`irq lsp`) بلا تبعيات: تشخيصات أثناء الكتابة بمواقع UTF-16 صحيحة، وتنسيق، وتعريف، وhover. مختبر بجلسة بروتوكول كاملة. إعداد المحررات في [`docs/editors.md`](docs/editors.md).
- [x] workflow لبناء binaries للأنظمة الثلاثة عند tag (`.github/workflows/release.yml`). **لم يُشغَّل بعد**، لأن runners المستودع لم يثبت عملها.
- [ ] امتداد VS Code مخصص.
- [ ] LSP على مستوى المشروع (حل `use` بين الملفات).
- [ ] backend أصلي (Cranelift). مؤجل: الـbackend الحالي عبر Rust مثبت بالاختبار التفاضلي، وCranelift يضيف تبعيات كبيرة.

## المرحلة K — الأمن والجودة قبل الإنتاج

- [x] **مفسّر مرجعي مستقل** (`crates/irq-interp`) يعرّف الدلالة مباشرة من HIR، دون Rust. يطابق القيم المتوقعة لكل اختبارات الـbenchmark الـ260، و`irq interpret` يشغّل البرامج بلا `rustc`.
- [x] **اختبار تفاضلي للـbackend:** الكود المولّد والمفسّر متفقان على 2,848 مدخلاً عشوائياً، متحيزاً للحدود (MIN، MAX، 0، ±1)، لكل دوال الحلول المرجعية والأمثلة: القيم، والأخطاء المعلنة، ونوع الـtrap.
- [x] `#![forbid(unsafe_code)]` في كل crates المترجم. clippy بـ`-D warnings` في CI.
- [x] مراجعة التبعيات: صفر تبعيات وقت تشغيل للمترجم، و`serde_json` للاختبارات فقط. الأدوات الخارجية `rustc` و`z3` تُستدعى كعمليات منفصلة.
- [x] سياسة أمان والإبلاغ عن الثغرات: [`SECURITY.md`](SECURITY.md).
- [ ] fuzz مستمر لكل المراحل (cargo-fuzz يحتاج nightly). الموجود fuzz حتمي وتفاضلي للـparser والـgrammar والـbackend.
- [ ] توليد برامج IRQ عشوائية كاملة (لا مدخلات عشوائية فقط) لاختبار الـbackend.

## المرحلة L — إصدار 1.0

- [x] مواصفة موحدة [`docs/spec.md`](docs/spec.md) تحل محل 0.1 والتعديلات كمرجع، وسياسة توافق في [`docs/release-1.0.md`](docs/release-1.0.md).
- [x] [`CHANGELOG.md`](CHANGELOG.md)، والإصدار 0.8.0.
- [ ] **إطلاق 1.0: محجوب** بالبوابتين في `release-1.0.md`: تشغيل الـbenchmark (المرحلة C)، ونجاح CI على الأنظمة الثلاثة. لا يُجمَّد ما لم يُثبت أنه يستحق.

---

## سجل الدفعات

| التاريخ | الدفعة | الدليل | ملاحظة |
|---|---|---|---|
| 2026-11-21 | loader أولي و`check-project` | `irq-project` tests؛ commit `0174d6d` | فحص كل وحدة مستقلة؛ لا cross-module resolution |
| 2026-11-21 | دعم unit `()` | workspace test/clippy/fmt | parameter/local/return end-to-end |
| 2026-11-21 | lexer/parser conformance وCRLF وspans وfuzz-smoke | `ebnf_conformance`، اختبارات lexer/parser | لا يغلق parser المعياري |
| 2026-11-23 | **IRQ 0.2:** نتائج صريحة، عقود وقت تشغيل، backend من HIR، `run`/`prompt` | `cargo test --workspace` (كل الاختبارات)، clippy `-D warnings`، `tests/end_to_end.rs`، `tests/results_and_contracts.rs` | إصلاح خطأ تصادم أسماء في backend |
| 2026-11-27 | **المرحلة L (تحضير):** مواصفة موحدة، CHANGELOG، سياسة توافق، الإصدار 0.8.0 | — | إطلاق 1.0 محجوب بالمرحلة C والـCI |
| 2026-11-27 | **المرحلة J:** formatter يحفظ التعليقات، LSP، workflow للإصدار | اختبارات `formatting::*` (المعنى والـidempotence)، جلسة LSP كاملة، 159 اختباراً | release workflow غير مجرَّب |
| 2026-11-27 | **المرحلة K:** مفسّر مرجعي، `irq interpret`، اختبار تفاضلي backend↔مفسّر، `forbid(unsafe_code)`، SECURITY.md | `interpreter_matches_the_benchmark_oracle` (260)، `backend_agrees_with_the_interpreter_on_random_inputs` (2,848)، 155 اختباراً | المفسّر أسرع 19 مرة بعد التعديل في المكان |
| 2026-11-27 | **المرحلة I:** `irq verify` بـZ3 (proven/refuted/unknown) | `crates/irq-verify/tests/verify.rs` (القسمة، الـtraps، الـshort-circuit، العقود الضعيفة)، إعادة إنتاج الأمثلة المضادة وقت التشغيل، 152 اختباراً | الحلقات unknown |
| 2026-11-26 | **المرحلة H (IRQ 0.7):** قدرة `Dir`، آثار مفروضة، جمل استدعاء، حد زمني، threat model | `dir_capability_cannot_reach_outside_its_root` (هجمات `..`/مطلق/روابط/كتابة عبر رابط)، اختبارات الآثار والقدرات والمهلة، 145 اختباراً | فجوات TOCTOU والذاكرة موثقة |
| 2026-11-26 | **المرحلة G (IRQ 0.6):** `use`، أسماء مؤهلة، `pub struct`، خصوصية، كشف الدورات، ترجمة وتشغيل المشاريع | 5 اختبارات CLI للمشاريع، `examples/project`، الـgrammar (51 برنامجاً صالحاً) | — |
| 2026-11-26 | **المرحلة E:** parser على tokens، استرداد أخطاء متعددة، spans للجمل | `differential::*` (ASTs متطابقة، 0 اختلاف)، اختبارات CLI للأخطاء المتعددة والنطاق الدقيق، 135 اختباراً | أُصلح خطأ في الاسترداد كان يتخطى رأس الدالة التالية |
| 2026-11-25 | **IRQ 0.5 + المرحلة D:** structs، `continue`، قوائم متداخلة، إثبات الحدود؛ GBNF مختبرة؛ `fixes` و`irq fix`؛ few-shot و`--autofix` | 131 اختباراً، `tools/test_grammar.py` (48 صالحاً، 11 خاطئاً، 0 فشل)، benchmark 260/260 بثلاث لغات | المرحلة C محجوبة بإعداد المفتاح |
| 2026-11-24 | **IRQ 0.4:** `list<T>`، `for`، دوال القوائم والنصوص، `+` للنصوص، تعديل في المكان | end-to-end `lists_and_strings_run_end_to_end` و`for_loops_iterate_a_snapshot_and_support_break`، اختبارات الفاحص، benchmark 35 مهمة 260/260 بثلاث لغات | إصلاح: استنتاج نوع literal القائمة في المقارنات، وهروب Unicode في الـharness |
| 2026-11-24 | **IRQ 0.3:** `else if`، `else` اختياري، `break`، تحويلات صريحة، سطر الخطأ الدقيق | `tests/control_and_conversions.rs`، end-to-end `else_if_optional_else_break_and_conversions_run_end_to_end`، الحلول المرجعية 203/203 بلا جمل حشو | الـbenchmark الحقيقي ما زال مؤجلاً |
| 2026-11-23 | **benchmark:** 27 مهمة، 203 اختبار، حلول مرجعية بثلاث لغات، مولّد ومقيّم | `bench/run.py` 203/203 لكل لغة؛ `bench/generate.py --mock` | التشغيل على نموذج حقيقي معلّق لغياب API key |

## آلية التحديث

1. حدّث البنود التي تغيّرت فعلياً فقط، مع اختبار pass/fail لكل ميزة.
2. شغّل `cargo test --workspace` و`cargo clippy --workspace --all-targets -- -D warnings` و`cargo fmt --all -- --check` و`python3 bench/run.py --lang irq --solutions bench/reference/irq`.
3. أضف سطراً لسجل الدفعات مع الدليل.

## إطار العمل `irq-web` — مقترح، مشروط ببوابة المرحلة C

الدراسة الكاملة في [`docs/framework/`](docs/framework/00-README.md).

- [x] W0: `enum`، و`opt`، و`map`، وJSON (`bytes` مؤجل).
- [x] W1: برامج سطر الأوامر.
- [x] W2.1: أول خادم: ميزات، وroutes من الملفات، و`Path`/`Query`/`Payload`، وJSON، و`errors.irq`، و`irq web check/routes/build/serve` ([`docs/web.md`](docs/web.md)).
- [x] W2.2: `shared/`، ونقاء `model.irq`، و`irq web new/add/map/explain`، و`dev` بالمفسّر (نفس الردود بايت ببايت)، ومسار الحقل في أخطاء 400.
- [ ] تنبيه `_id: i64` (يحتاج نظام تنبيهات في اللغة).
- [x] W3.1: `test` داخل اللغة (L9) و`irq test`، و`irq web test` (اختبارات IRQ + حالات `tests.http.toml` + `--cover`).
- [x] W3.2: قاعدة البيانات SQLite: قدرة `Db`، و`query`/`query_one`/`query_opt`/`execute`/`insert`، وSQL حرفي، وmigrations، وفحص كل استعلام مقابل المخطط، وملكية الجداول بالـauthorizer، وtransaction لكل طلب، وبناء بـcargo.
- [ ] PostgreSQL، و`db: fresh` داخل `test`.
- [x] W4.1: `auth:` إجباري، و`CurrentUser`، وجلسات bearer، وArgon2، و401/403 بنفس الطريقة بكل مكان.
- [x] W4.2a: `irq web audit`، و`irq web openapi`.
- [ ] W4.2b: قدرة `Http` بقائمة نطاقات، و`Secrets`، وLSP للإطار.
- [ ] W5: تطبيقات مرجعية وbenchmark الإطار.
