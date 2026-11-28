# مواصفة IRQ المرجعية (0.8، ومعها `enum` غير المُصدر بعد)

**هذه الوثيقة هي المرجع الوحيد للغة كما هي منفذة الآن.** تجمع [`irq-0.1-language-spec.md`](irq-0.1-language-spec.md) وكل تعديلات [`irq-0.2-changes.md`](irq-0.2-changes.md)، وتلك الوثيقتان سجل تاريخي لأسباب القرارات. عند أي تعارض، هذه الوثيقة هي المرجع. والسلوك الدقيق يعرّفه المفسّر المرجعي `crates/irq-interp`، الذي يطابقه الـbackend باختبار تفاضلي.

## 1. الملف والوحدة

```
mod name
use other            # صفر أو أكثر، مباشرة بعد mod
[pub] struct S       # بأي ترتيب مع الدوال
  field: Type
[pub] enum E         # بأي ترتيب مع الدوال
  Variant            # بلا حقول
  Variant(f: T, ...) # بحقول مسماة
[pub] fn f(p: T, ...) -> R [| err(E1, E2)]
  reads: none|fs     # اختياري
  writes: none|fs    # اختياري
  requires: <bool>   # اختياري، الافتراضي true
  ensures: <bool>    # اختياري، الافتراضي true؛ result = القيمة المرجعة
  body:
    <جمل>
```

- UTF-8، ونهايات الأسطر LF أو CRLF. الأسماء ASCII `[A-Za-z_][A-Za-z0-9_]*`، والكلمات المحجوزة لا تكون أسماء.
- المسافات فقط في الإزاحة (tabs مرفوضة). الأقسام بمسافتين، وجسم الدالة بأربع، وكل كتلة متداخلة تزيد مسافتين.
- التعليقات أسطر كاملة تبدأ بـ`#`. التعليق بعد الكود في نفس السطر مرفوض.
- مسافة إلزامية بعد الفواصل، وحول `and`/`or`، وبعد `:` في المعاملات والحقول، وحول `->` و`|`. (`irq fmt` يكتب الشكل القانوني.)

## 2. الأنواع

| النوع | القيم |
| --- | --- |
| `i32` `i64` `u32` `u64` | أعداد صحيحة بالعرض المذكور |
| `bool` | `true` `false` |
| `str` | نص Unicode، والطول والفهرسة بالحروف (code points) |
| `()` | قيمة واحدة `()` |
| `list<T>` | `T` أي نوع عدا `()` و`Dir`، والقوائم تتداخل |
| `S` أو `m.S` | struct معرّف |
| `E` أو `m.E` | enum معرّف: قيمته variant واحد من عدة (§13) |
| `Dir` | قدرة على مجلد، يمنحها المضيف فقط (§9) |

- **كل القيم قيم:** الإسناد والتمرير ينسخان، ولا aliasing ولا null ولا مراجع.
- لا تحويل ضمني. الـliteral الصحيح يأخذ نوعه من السياق (افتراضياً `i32`)، وكذلك literal القائمة.
- التحويل صريح: `to_i32` `to_i64` `to_u32` `to_u64`. ما لا يخسر بيانات استدعاء عادي، وما قد يخسر يفشل بـ`Overflow` ويحتاج `try`/`match`.

## 3. الجمل

| الجملة | قواعد |
| --- | --- |
| `let [mut] x: T = e` | النوع إلزامي، ولا إعادة تعريف لاسم في الدالة |
| `x = e` | `x` معرّف بـ`let mut` |
| `x.f.g = e` | `x` معرّف بـ`let mut` |
| `return e` | آخر جملة في كتلتها |
| `f(...)` / `try f(...)` | قيمتها `()` حصراً |
| `if c:` / `else if c:` / `else:` | `else` اختياري، و`if` بلا `else` لا يثبت الرجوع |
| `while c:` | لا يثبت الرجوع |
| `for x in xs:` | `xs` قائمة، والمرور على نسخة منها |
| `break` / `continue` | داخل `while`/`for`، وآخر جملة في كتلتها |
| `match call:` ثم `ok(v):` و`err(e):` | الفرعان إلزاميان بهذا الترتيب |
| `match e:` ثم `Variant:` أو `Variant(v):` | على قيمة enum: فرع لكل variant بترتيب التعريف، بلا `_` (§13) |

كل مسار في الدالة ينتهي بـ`return`.

## 4. التعابير

الأسبقية من الأضعف: `or`، `and`، المقارنة (غير متسلسلة)، `+ -`، `* / %`، ثم الأحادي `not` و`-` و`try`، ثم postfix `.field` والاستدعاء.

- `and`/`or` بتقييم مختصر (short-circuit).
- `==`/`!=` لكل الأنواع عدا `Dir`، والترتيب (`<` ...) للأعداد فقط.
- `+` بين نصين يدمجهما.
- البناء: `S(a: 1, b: 2)` بكل الحقول بأسمائها، بأي ترتيب. والـvariant: `V` أو `V(a: 1)` أو `m.V(...)`.
- الاستدعاء: `f(x)`، أو مؤهلاً `m.f(x)`.

## 5. الحساب

- `+ - * /` `%` والسالب الأحادي checked: الخروج عن مجال النوع **trap** `Overflow`، والقسمة على صفر trap `DivisionByZero`.
- القسمة تقرّب نحو الصفر، و`a % b` بإشارة `a`. `MIN / -1` و`MIN % -1` تعطيان `Overflow`.
- الثابت الذي يثبت فشله يُرفض عند الترجمة.
- للاسترداد بدل الـtrap: `checked_add/sub/mul` تفشل بـ`Overflow`، و`checked_div/rem` بـ`DivisionByZero` أو `Overflow`.

## 6. الأخطاء والـtraps

- **خطأ معلن:** `-> T | err(A, B)`. كل `return` في هذه الدالة `ok(v)` أو `err(A)`. استدعاء دالة قابلة للفشل لا يُستخدم كقيمة إلا عبر `try` (يتطلب أن تعلن الدالة الحالية كل أخطاء المستدعى) أو `match`. في فرع `err(e)`، `return err(e)` يعيد رفع الخطأ.
- **trap:** `Overflow`، `DivisionByZero`، `ContractViolation`، `OutOfBounds`. يوقف البرنامج ولا يُلتقط. `ContractViolation` لا يُعلن كخطأ.
- **أسماء أخطاء المكتبة:** `Overflow`، `DivisionByZero`، `OutOfBounds`، `InvalidNumber`، `NotFound`، `Denied`، `InvalidPath`، `InvalidData`، `IoError`.

## 7. العقود

- `requires` يُفحص عند الدخول، و`ensures` عند كل رجوع ناجح (لا عند `err`). الفشل trap `ContractViolation`.
- العقد تعبير `bool` يرى المعاملات و`result` فقط، ولا يؤدي IO.
- `irq verify` يحاول إثبات العقود ساكناً (§12).

## 8. الدوال المدمجة

| الدالة | النتيجة | الفشل |
| --- | --- | --- |
| `len(list or str)` | `u64` | |
| `push(xs, v)` | قائمة جديدة | |
| `get(xs, i)` | عنصر | `OutOfBounds`* |
| `set(xs, i, v)` | قائمة جديدة | `OutOfBounds`* |
| `split(s, sep)` | `list<str>`، و`""` يعطي الحروف | |
| `char_at(s, i)` / `code_at(s, i)` | `str` / `u32` | `OutOfBounds` |
| `slice(s, a, b)` | الحروف `a..b` | `OutOfBounds` |
| `to_str(int or bool or str)` | `str` | |
| `parse_i64(s)` | `i64` | `InvalidNumber` |
| `checked_*`، `to_*` | §5، §2 | |
| ملفات | §9 | |

\* داخل `while i < len(xs):` (أو `and` يحتويه)، `get(xs, i)` و`set(xs, i, v)` بلا فشل، ما لم يتغير `i` أو يُستبدل `xs` قبلها. `xs = push(xs, v)` و`xs = [try] set(xs, i, v)` تعدّل في المكان.

## 9. الآثار والملفات

- لا سلطة محيطة. الملفات عبر `Dir` فقط، ويمنحه المضيف كوسيط. لا يُصنع، ولا يُخزن في struct أو list. `subdir` يضيّقه.
- `read_text(d, p) -> str`، `write_text(d, p, t) -> ()`، `list_dir(d, p) -> list<str>`، `path_exists(d, p) -> bool`، `subdir(d, p) -> Dir`. أخطاؤها: `NotFound`، `Denied`، `InvalidPath`، `InvalidData`، `IoError`.
- القراءة تتطلب `reads: fs`، والكتابة `writes: fs`. والتصريح ينتقل عبر الاستدعاءات.
- المسار نسبي، بلا `..` ولا `.` ولا `\` ولا `:` ولا NUL، وكل رابط رمزي مرفوض. على Windows تُرفض أيضاً أسماء الأجهزة (`CON` و`NUL` و`COM1`...) والمكوّن المنتهي بنقطة أو مسافة. حدود الحماية في [`threat-model.md`](threat-model.md).

## 10. الوحدات

`use m` يتيح `m.f(...)` و`m.S` و`m.S(...)` و`m.E` و`m.V` و`m.V(...)`. وحدها `pub fn` و`pub struct` و`pub enum` مرئية من الخارج، و`pub` لا يكشف struct أو enum خاصاً. لا دورات استيراد. المشروع ملف `irq.toml` (انظر [`project-format.md`](project-format.md)).

## 11. التشغيل

| الأمر | الخرج |
| --- | --- |
| `irq check f.irq` | JSON: `status: ok` أو تشخيصات (schema 1.1.0 في [`diagnostic.schema.json`](diagnostic.schema.json)) |
| `irq run f.irq fn args...` / `irq interpret ...` | `{"status":"ok","value":...}` (0)، `err` (1)، `usage_error` (2)، `trap` (3)، `timeout` (4) |
| `irq check-project`، `run-project`، `emit-rust-project` | للمشاريع |
| `irq fmt`، `irq fix`، `irq lsp`، `irq prompt` | أدوات |
| `irq verify f.irq` | §12 |

وسيط `Dir` في `run` مسار مجلد يمنحه المستخدم. المهلة `IRQ_TIMEOUT_SECONDS` (الافتراضي 10).

## 12. التحقق الساكن

`irq verify` يعطي لكل دالة: `proven`، أو `refuted` مع مثال مضاد يُعاد إنتاجه بالتشغيل، أو `unknown` مع السبب، أو `no_contracts`.
- **المعنى:** صحة جزئية بالنسبة للـtraps، وإثبات modular بعقود المستدعين.
- **الجزء المدعوم:** كود الأعداد والـbool بلا حلقات.

## 13. الـenums

- **التعريف:** `[pub] enum E` ثم variant بكل سطر بمسافتين: `V` أو `V(f: T, g: U)`. حقل واحد على الأقل داخل القوسين، ولا حقول مكررة.
- **الأسماء:** أسماء الـvariants فريدة في الوحدة كلها (لا يتشارك enumان اسم variant)، ولا تساوي اسم struct أو enum أو دالة أو دالة مدمجة. ولا متغير أو معامل باسم variant.
- **الحقول:** أي نوع عدا `Dir` و`()`. والـenum لا يحتوي نفسه مباشرة، فقط عبر `list` (`Node(children: list<Tree>)`).
- **البناء:** `V` للـvariant بلا حقول، و`V(f: 1, g: 2)` بكل الحقول بأسمائها وبأي ترتيب. والكتابة بدون أسماء الحقول، أو `V` لـvariant له حقول، خطأ.
- **`match e:`** فرع واحد لكل variant **بترتيب التعريف**، ولا فرع `_`. الفرع `V:` للـvariant بلا حقول، و`V(name):` لـvariant بحقول، و`name` يحمل الحقول (`name.f`). الأسماء في الفروع بلا اسم الوحدة.
- **الرجوع:** `match` كل فروعه تنتهي بـ`return` يثبت الرجوع، وإلا يحتاج `return` بعده.
- **المقارنة:** `==`/`!=` تقارن الـvariant والحقول. لا ترتيب (`<`). ولا حقول للـenum نفسه: الحقول عبر `match` فقط.
- **الخرج:** `irq run` يطبع `"V"`، أو `{"V":{"f":1}}`.
- **التحقق:** `irq verify` يعطي `unknown` للدوال التي تستخدم enums.
