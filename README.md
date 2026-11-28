# IRQ

لغة برمجة موجّهة للكود الذي تولّده نماذج الذكاء الاصطناعي، مع فحص صريح للأنواع والأخطاء والآثار الجانبية.

## القرار المعماري

- تنفيذ المترجم والأدوات بلغة Rust.
- تبقى دلالة IRQ مستقلة عن Rust؛ لا تعتبر IRQ مجرد صياغة بديلة له.
- في المرحلة الأولى، يمكن توليد Rust كـ backend مؤقت للاستفادة من النظام البيئي والتحسينات.
- تثبت واجهات AST وHIR وIR قبل إضافة backend أصلي مثل Cranelift أو LLVM.

## مراحل المترجم

`source -> lexer -> parser -> AST -> name/type/result/contract checks -> typed HIR -> Rust backend -> rustc`

الـRust backend يولّد الكود من typed HIR. العقود (`requires`/`ensures`) تُفرض وقت التشغيل، لكنها لا تُثبت ساكناً.

## ما الجديد في IRQ 0.2 إلى 0.7

```irq
mod demo

pub fn parse_digit(code: u32) -> u32 | err(NotADigit)
  body:
    if code >= 48 and code <= 57:
      return ok(code - 48)
    else:
      return err(NotADigit)

pub fn clamp(value: i32, low: i32, high: i32) -> i32
  requires: low <= high
  ensures: result >= low and result <= high
  body:
    if value < low:
      return low
    else:
      if value > high:
        return high
      else:
        return value
```

- أخطاء صريحة `T | err(...)` مع `ok`، `err`، `try`، و`match` شامل. يرفض المترجم أي نتيجة قابلة للفشل لم تُعالج.
- أدوات المطور: `irq fmt` يحفظ التعليقات، و`irq lsp` لمحررات VS Code وNeovim وHelix ([`docs/editors.md`](docs/editors.md)).
- `irq interpret` يشغّل البرامج بمفسّر مرجعي مستقل بلا `rustc`. واختبار تفاضلي يثبت أن الكود المولّد يطابقه على آلاف المدخلات.
- `irq verify` يثبت العقود رياضياً بـZ3 (`proven`)، أو يعطي مثالاً مضاداً حقيقياً (`refuted`)، أو يقول `unknown` مع السبب. انظر `examples/verified.irq`.
- ملفات عبر قدرة `Dir` يمنحها المضيف: لا مسارات مطلقة، ولا `..`، ولا روابط رمزية. `reads: fs`/`writes: fs` مفروضة على كل استدعاء. حدود الحماية موثقة في [`docs/threat-model.md`](docs/threat-model.md).
- مشاريع متعددة الملفات: `use geo` ثم `geo.Point(x: 1, y: 2)` و`math.add(...)`، مع خصوصية `pub` وكشف دورات الاستيراد. `irq run-project examples/project app demo`.
- parser على tokens يعرض كل الأخطاء المستقلة دفعة واحدة، ويحدد موقع الجملة بالضبط.
- `struct` بدلالة القيمة (`Point(x: 1, y: 2)`، `p.x = 3`)، و`continue`، وقوائم متداخلة، وإثبات الحدود داخل `while i < len(xs)`.
- grammar GBNF مختبرة لـconstrained decoding (`docs/llm/irq.gbnf`)، و`irq fix` يطبق الإصلاحات الآلية من التشخيصات.
- قوائم `list<T>` و`for x in xs:`، ودوال نصوص (`split`, `slice`, `parse_i64`...)، و`+` لدمج النصوص.
- `else if`، و`else` اختياري، و`break`، وتحويلات صريحة `to_u64(x)` (التي قد تخسر بيانات تحتاج `try`). أخطاء الفاحص تشير إلى سطر الجملة نفسها.
- `checked_add/sub/mul/div/rem` لاسترداد الفيضان. العمليات العادية تتوقف بـtrap بدل الالتفاف الصامت.
- عقود تُفرض وقت التشغيل، وأقسام التوقيع اختيارية ما عدا `body:`.
- `irq run file.irq fn args...` يشغّل الدالة ويطبع JSON. `irq prompt` يطبع دليل كتابة IRQ للنماذج.
- benchmark في [`bench/`](bench/README.md) لقياس هل تكتب النماذج IRQ أصح من Python وRust. **هذا هو السؤال الذي يقرر مستقبل المشروع.**

## وثائق التصميم والبحث

- **[المواصفة المرجعية الموحدة](docs/spec.md)**، و[CHANGELOG](CHANGELOG.md)، و[الطريق إلى 1.0](docs/release-1.0.md)
- [خارطة المراحل](TODO.md)
- [تغييرات IRQ 0.2](docs/irq-0.2-changes.md)، وهي تعدّل [المواصفة المعيارية لـIRQ 0.1](docs/irq-0.1-language-spec.md)
- [دليل IRQ للنماذج](docs/llm/irq-llm-guide.md)
- [قواعد EBNF للـsubset المنفذ](docs/implemented-subset.ebnf)
- [سجل القرارات](docs/decisions.md)
- [بحث أخطاء الكود المولّد ومخاطره](docs/ai-code-risk-research.md)
- [عقد كتابة IRQ بواسطة نماذج AI](docs/ai-authoring-contract.md)
- [المعمارية](docs/architecture.md)، [HIR والملكية](docs/hir-and-ownership.md)، [صيغة المشروع](docs/project-format.md)، [سياسة التبعيات](docs/dependency-policy.md)، [JSON Schema للتشخيصات](docs/diagnostic.schema.json)

## بناء المشروع

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p irq -- check examples/hello.irq
cargo run -p irq -- check-project ./my-project
cargo run -p irq -- check examples/if_mixed_return.irq
cargo run -p irq -- check examples/integer_boundaries.irq
cargo run -p irq -- check examples/strings.irq
cargo run -p irq -- check examples/results.irq
cargo run -p irq -- run examples/results.irq safe_mul 18446744073709551615 2
cargo run -p irq -- prompt
python3 bench/run.py --lang irq --solutions bench/reference/irq
cargo run -p irq -- check examples/while_count.irq
cargo run -p irq -- fmt examples/hello.irq > /tmp/hello.formatted.irq
cargo run -p irq -- emit-rust examples/checked_arithmetic.irq > /tmp/checked_arithmetic.rs
rustc --crate-type lib /tmp/checked_arithmetic.rs -o /tmp/libchecked_arithmetic.rlib
cargo run -p irq -- emit-rust examples/strings.irq > /tmp/strings.rs
rustc --crate-type lib /tmp/strings.rs -o /tmp/libstrings.rlib
cargo run -p irq -- build examples/checked_arithmetic.irq /tmp/libchecked_arithmetic.rlib
```

## الحالة الحالية

- المترجم ينفذ IRQ 0.7 كما في `docs/implemented-subset.ebnf`. لا توجد بعد: enums، maps، IO، أو إثبات ساكن للعقود.
- الحد الأدنى لإصدار Rust هو 1.88.0. لا توجد تبعيات وقت تشغيل للمترجم.
- إعداد CI موجود، لكن نجاح runners البعيدة لم يُثبت بعد.
- **لا يثبت المترجم صحة العقود.** العقود فحوص وقت تشغيل فقط. آثار الملفات مفروضة، والوصول محصور بالمجلد الممنوح، لكن هذا ليس sandbox على مستوى نظام التشغيل (انظر threat-model).

```sh
cargo run -p irq -- run examples/results.irq two_digits 52 55
# {"status":"ok","value":47}
```
