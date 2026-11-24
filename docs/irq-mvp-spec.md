# IRQ — نطاق التنفيذ الحالي (0.2)

**هذا الملف يلخص ما ينفذه compiler الآن، ولا يحل محل المواصفة المعيارية.** القرارات النهائية للغة ودلالاتها وأمثلة pass/fail موجودة في [`irq-0.1-language-spec.md`](irq-0.1-language-spec.md). الملف [`implemented-subset.ebnf`](implemented-subset.ebnf) يصف subset المنفذ حالياً. نجاح البرنامج في هذا subset لا يعني توافق compiler الكامل مع IRQ 0.1.## ما ينفذ الآن

الـCLI يوفر `check`, `check-project`, `emit-rust`, `build` (rlib), `run`, `prompt`, و`fmt`. اللغة المنفذة: وحدة واحدة، أنواع `i32/i64/u32/u64/bool/str/()`، `let`/`let mut`، الإسناد، `return`، `if` و`else if` و`else` الاختياري، `while` و`break`، تحويلات `to_i32/to_i64/to_u32/to_u64`، استدعاءات محلية، دوال قابلة للفشل `T | err(...)` مع `ok/err/try/match`، دوال `checked_*` المدمجة، وعقود `requires/ensures` مفروضة وقت التشغيل. أقسام التوقيع اختيارية ما عدا `body:`.

الفاحص يتحقق من الأنواع، والثبات، والتواقيع، وشروط `bool`، وتدفق الرجوع، والثوابت، ومعالجة كل نتيجة قابلة للفشل، واحتواء الأخطاء في `try`، وأنواع العقود. الـbackend يولّد Rust من typed HIR: العمليات العادية trap عند الفيضان، والعقود تُفحص في wrapper.

## غير منفذ بعد

`Result<T,E>` كنوع محلي، `for`/`continue`، collections، `struct`/`enum`، `use` والوحدات المتعددة، فحص `reads/writes` وIO، إثبات العقود (SMT)، وعزل البرامج. لا يوجد ضمان memory safety أو sandbox.



## أوامر التحقق

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p irq -- check examples/hello.irq
cargo run -p irq -- check examples/while_count.irq
cargo run -p irq -- build examples/while_count.irq /tmp/irq_while_count.rlib
cargo run -p irq -- run examples/results.irq clamp 50 1 10
```

حالة كل ميزة في [`TODO.md`](../TODO.md). تُحدّث هذه الوثيقة عند كل تغيير تنفيذي، مع الحفاظ على الفصل بين قرار اللغة وما ينفذه compiler فعلياً.
