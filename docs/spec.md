# مواصفة IRQ المرجعية (1.0)

**هذه الوثيقة هي المرجع الوحيد للغة كما هي منفذة الآن.** تجمع [`irq-0.1-language-spec.md`](irq-0.1-language-spec.md) وكل تعديلات [`irq-0.2-changes.md`](irq-0.2-changes.md)، وتلك الوثيقتان سجل تاريخي لأسباب القرارات. عند أي تعارض، هذه الوثيقة هي المرجع. والسلوك الدقيق يعرّفه المفسّر المرجعي `crates/irq-interp`، الذي يطابقه الـbackend باختبار تفاضلي.

## 1. الملف والوحدة

```
mod name
use other            # صفر أو أكثر، مباشرة بعد mod
[pub] struct S       # بأي ترتيب مع الدوال
  field: Type
[pub] enum E[<T>]    # بأي ترتيب مع الدوال؛ <T> اختياري (§18)
  Variant            # بلا حقول
  Variant(f: T, ...) # بحقول مسماة
[pub] const NAME: T = literal   # §21
[pub] type Name = base           # §19
[pub] fn f[<T, U>](p: T, ...) -> R [| err(E1, E2)]   # <T, U> اختياري (§18)
  reads: none|clock, env, fs, io   # اختياري، موارد مفصولة بـ", "
  writes: none|fs, io              # اختياري
  requires: <bool>   # اختياري، الافتراضي true
  ensures: <bool>    # اختياري، الافتراضي true؛ result = القيمة المرجعة
  body:
    <جمل>
test "name"          # §22، بنفس الملف
  body:
    <جمل>
```

- UTF-8، ونهايات الأسطر LF أو CRLF. الأسماء ASCII `[A-Za-z_][A-Za-z0-9_]*`، والكلمات المحجوزة (الملحق أ) لا تكون أسماء. حجم الملف 1 MiB و100,000 token كحد أعلى.
- المسافات فقط في الإزاحة (tabs مرفوضة). الأقسام بمسافتين، وجسم الدالة بأربع، وكل كتلة متداخلة تزيد مسافتين.
- التعليقات أسطر كاملة تبدأ بـ`#`. التعليق بعد الكود في نفس السطر مرفوض.
- مسافة إلزامية بعد الفواصل، وحول `and`/`or`، وبعد `:` في المعاملات والحقول، وحول `->` و`|`. (`irq fmt` يكتب الشكل القانوني.)

## 2. الأنواع

| النوع | القيم |
| --- | --- |
| `i32` `i64` `u32` `u64` | أعداد صحيحة بالعرض المذكور |
| `bool` | `true` `false` |
| `str` | نص Unicode، والطول والفهرسة بالحروف (code points) |
| `dec` | عدد عشري دقيق، 6 منازل (للفلوس) |
| `f64` | عدد عشري ثنائي 64-bit، منتهٍ دايماً (§20) |
| `()` | قيمة واحدة `()` |
| `list<T>` | `T` أي نوع عدا `()` و`Dir`، والقوائم تتداخل |
| `S` أو `m.S` | struct معرّف |
| `E` أو `m.E` | enum معرّف: قيمته variant واحد من عدة (§13) |
| `opt<T>` | `some(v)` أو `none`: قيمة قد تكون غائبة (§14) |
| `map<K, V>` | قيم بالمفتاح، مرتبة بالمفتاح دائماً (§15) |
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
| `for i in range(a, b):` | يعدّ من `a` إلى ما قبل `b`، وتُحسب `a` و`b` مرة وحدة. الطرفان من نوع صحيح واحد (الثابت يأخذ نوع الطرف الآخر، وثابتان يعطيان `i64`). `range` بغير هذا المكان خطأ. ومع `range(a, len(xs))` و`i` من `u64`، `get(xs, i)` و`set(xs, i, v)` بلا فشل ما دام جسم الحلقة لا يقصّر `xs` |
| `break` / `continue` | داخل `while`/`for`، وآخر جملة في كتلتها |
| `match call:` ثم `ok(v):` و`err(e):` | الفرعان إلزاميان بهذا الترتيب |
| `match e:` ثم `Variant:` أو `Variant(v):` | على قيمة enum: فرع لكل variant بترتيب التعريف، بلا `_` (§13) |
| `match o:` ثم `some(v):` و`none:` | على `opt<T>`: الفرعان إلزاميان بهذا الترتيب (§14) |
| `pass` | السطر الوحيد لفرع `match` لا يفعل شيئاً، ولا يُكتب بمكان آخر |
| `let x: T = match e:` / `x = match e:` / `return match e:` | `match` يعطي قيمة: كل فرع سطر واحد `Pattern: value`، بنفس فروع جملة `match` وترتيبها، وكل قيمة من نوع الهدف. مع `let` لا يقرأ أي فرع `x`، و`x` بعدها بنفس قابلية التغيير المعلنة |

كل مسار في الدالة ينتهي بـ`return`.

## 4. التعابير

الأسبقية من الأضعف: `or`، `and`، المقارنة (غير متسلسلة)، `+ -`، `* / %`، ثم الأحادي `not` و`-` و`try`، ثم postfix `.field` والاستدعاء.

- `and`/`or` بتقييم مختصر (short-circuit).
- `==`/`!=` لكل الأنواع عدا `Dir`، والترتيب (`<` ...) للأعداد فقط.
- `+` بين نصين يدمجهما.
- البناء: `S(a: 1, b: 2)` بكل الحقول بأسمائها، بأي ترتيب. والـvariant: `V` أو `V(a: 1)` أو `m.V(...)`.
- الاستدعاء: `f(x)`، أو مؤهلاً `m.f(x)`.
- الـclosure: `x => expr`، ومكانه الوحيد آخر وسيط لـ`filter` و`map` و`any` و`every` و`first_where` و`sort_by`. `x` عنصر واحد من القائمة، واسمه جديد (مو متغير محلي ولا معامل ولا ثابت). الجسم تعبير واحد يقرأ المتغيرات المحيطة وما يغيّرها، وما يستخدم `try`، وآثاره (IO، قاعدة البيانات) تنحسب على الدالة اللي هو بيها.

## 5. الحساب

- `+ - * /` `%` والسالب الأحادي checked: الخروج عن مجال النوع **trap** `Overflow`، والقسمة على صفر trap `DivisionByZero`.
- القسمة تقرّب نحو الصفر، و`a % b` بإشارة `a`. `MIN / -1` و`MIN % -1` تعطيان `Overflow`.
- الثابت الذي يثبت فشله يُرفض عند الترجمة.
- للاسترداد بدل الـtrap: `checked_add/sub/mul` تفشل بـ`Overflow`، و`checked_div/rem` بـ`DivisionByZero` أو `Overflow`.

## 6. الأخطاء والـtraps

- **خطأ معلن:** `-> T | err(A, B)`. كل `return` في هذه الدالة `ok(v)` أو `err(A)`. استدعاء دالة قابلة للفشل لا يُستخدم كقيمة إلا عبر `try` (يتطلب أن تعلن الدالة الحالية كل أخطاء المستدعى) أو `match`. في فرع `err(e)`، `return err(e)` يعيد رفع الخطأ. ويمكن أن يحمل الخطأ رسالة: `err(A, msg)` حيث `msg` من نوع `str`، وتقرؤها `error_message(e)` في فرع `err(e)` (`""` إن لم توجد). تبقى الرسالة مع `try` ومع إعادة الرفع، والمطابقة بالاسم فقط.
- **trap:** `Overflow`، `DivisionByZero`، `ContractViolation`، `OutOfBounds`. يوقف البرنامج ولا يُلتقط. `ContractViolation` لا يُعلن كخطأ.
- **أسماء أخطاء المكتبة:** القائمة الكاملة بالملحق ج. والمبرمج يعرّف أخطاءه بأي اسم `PascalCase` بـ`err(Name)` بالتوقيع.

## 7. العقود

- `requires` يُفحص عند الدخول، و`ensures` عند كل رجوع ناجح (لا عند `err`). الفشل trap `ContractViolation`.
- العقد تعبير `bool` يرى المعاملات و`result` فقط، ولا يؤدي IO.
- `irq verify` يحاول إثبات العقود ساكناً (§12).

## 8. الدوال المدمجة

| الدالة | النتيجة | الفشل |
| --- | --- | --- |
| `len(list or map or str)` | `u64` | |
| `push(xs, v)` | قائمة جديدة | |
| `get(xs, i)` | عنصر | `OutOfBounds`* |
| `set(xs, i, v)` | قائمة جديدة | `OutOfBounds`* |
| `split(s, sep)` | `list<str>`، و`""` يعطي الحروف | |
| `char_at(s, i)` / `code_at(s, i)` | `str` / `u32` | `OutOfBounds` |
| `slice(s, a, b)` | الحروف `a..b` | `OutOfBounds` |
| `to_str(x)` | `str` لعدد صحيح أو `bool` أو `str` أو `dec` أو `f64` | |
| `parse_i64(s)` | `i64` | `InvalidNumber` |
| `encode_json(v)` | `str` | |
| `decode_json(s)` | النوع من السياق | `InvalidData` |
| `filter(xs, x => c)` | العناصر اللي `c` بيها `true`، بترتيبها | |
| `map(xs, x => v)` | `list<V>` | |
| `any(xs, x => c)` / `every(xs, x => c)` | `bool`، ويوقف عند أول جواب | |
| `first_where(xs, x => c)` | `opt<T>` | |
| `sort_by(xs, x => k)` | القائمة مرتبة بالمفتاح (صحيح، `dec`، `f64`، `str` أو `bool`)، والمتساوي يبقى بترتيبه | |
| `sum(xs)` | مجموع قائمة صحيحة أو `dec` أو `f64` | trap `Overflow` |
| `checked_*`، `to_*` | §5، §2 | |
| `sort(xs)` / `reverse(xs)` | قائمة جديدة (`sort` لعناصر قابلة للترتيب) | |
| `min(a, b)` / `max(a, b)` / `abs(n)` | نفس النوع (`abs` لـ`i32` `i64` `dec` `f64`) | `abs`: `Overflow` للأصغر فقط |
| `error_message(e)` | `str` (§6) | |
| نصوص | §24 | |
| `dec` | §23 | |
| الوقت | §25 | |
| ملفات | §9 | |
| كل الدوال المدمجة مع أخطائها وآثارها | الملحق ب | |

\* داخل `for i in range(a, len(xs)):` (§3)، وداخل `while i < len(xs):` (أو `and` يحتويه)، `get(xs, i)` و`set(xs, i, v)` بلا فشل، ما لم يتغير `i` أو يُستبدل `xs` قبلها. `xs = push(xs, v)` و`xs = [try] set(xs, i, v)` تعدّل في المكان.

## 9. الآثار والملفات

- لا سلطة محيطة. الملفات عبر `Dir` فقط، ويمنحه المضيف كوسيط. لا يُصنع، ولا يُخزن في struct أو list. `subdir` يضيّقه.
- `read_text(d, p) -> str`، `write_text(d, p, t) -> ()`، `list_dir(d, p) -> list<str>`، `path_exists(d, p) -> bool`، `subdir(d, p) -> Dir`. أخطاؤها: `NotFound`، `Denied`، `InvalidPath`، `InvalidData`، `IoError`.
- القراءة تتطلب `reads: fs`، والكتابة `writes: fs`. والتصريح ينتقل عبر الاستدعاءات (انظر §17 لباقي الموارد).
- المسار نسبي، بلا `..` ولا `.` ولا `\` ولا `:` ولا NUL، وكل رابط رمزي مرفوض. على Windows تُرفض أيضاً أسماء الأجهزة (`CON` و`NUL` و`COM1`...) والمكوّن المنتهي بنقطة أو مسافة. حدود الحماية في [`threat-model.md`](threat-model.md).

## 10. الوحدات

`use m` يتيح `m.f(...)` و`m.S` و`m.S(...)` و`m.E` و`m.V` و`m.V(...)`. و`use m as a` يسمّي الوحدة `a` بهذا الملف: يُكتب `a.f(...)` فقط (و`m.` خطأ فيه)، ولا يُسمّى متغير أو معامل `a`. وحدها `pub fn` و`pub struct` و`pub enum` مرئية من الخارج، و`pub` لا يكشف struct أو enum خاصاً. لا دورات استيراد. المشروع ملف `irq.toml` (انظر [`project-format.md`](project-format.md)).

## 11. التشغيل

| الأمر | الخرج |
| --- | --- |
| `irq check f.irq` | JSON: `status: ok` أو تشخيصات (schema 1.1.0 في [`diagnostic.schema.json`](diagnostic.schema.json)) |
| `irq run f.irq fn args...` / `irq interpret ...` | `{"status":"ok","value":...}` (0)، `err` (1)، `usage_error` (2)، `trap` (3)، `timeout` (4) |
| `irq check-project`، `run-project`، `emit-rust-project`، `fetch` | للمشاريع (`fetch` ينزّل `[dependencies]` من git ويكتب `irq.lock`) |
| `irq fmt`، `irq fix`، `irq lsp`، `irq prompt` | أدوات |
| `irq verify f.irq` | §12 |

وسيط `Dir` في `run` مسار مجلد يمنحه المستخدم. المهلة `IRQ_TIMEOUT_SECONDS` (الافتراضي 10).

## 12. التحقق الساكن

`irq verify` يعطي لكل دالة: `proven`، أو `refuted` مع مثال مضاد يُعاد إنتاجه بالتشغيل، أو `unknown` مع السبب، أو `no_contracts`.
- **المعنى:** صحة جزئية بالنسبة للـtraps، وإثبات modular بعقود المستدعين.
- **الجزء المدعوم:** كود الأعداد والـbool، ويا حلقات `while` و`for i in range(a, b)` (ويا `break` و`continue`).
- **الحلقات:** ما تحتاج كتابة شي. الـinvariants تنستنتج تلقائياً: كل متغير تغيّره الحلقة ينقارن ويا `0`، وويا قيم المتغيرات قبل الحلقة، وويا المتغيرات اللي تتغير، وويا موقع الحلقة. والـsolver يشيل اللي ما يصح. المثال المضاد اللي يمر بحلقة أو باستدعاء يصير `refuted` بس إذا تشغيل الدالة عليه يكسر عقد فعلاً، وإلا يصير `unknown`.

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

## 14. القيم الاختيارية `opt<T>`

- **النوع:** `opt<T>` حيث `T` أي نوع يصلح عنصراً في قائمة، عدا `opt` آخر (`Dir` و`()` مرفوضان).
- **القيم:** `some(v)`، و`none` الذي يأخذ نوعه من السياق مثل `[]`. `some` و`none` كلمتان محجوزتان.
- **القراءة:** `opt<T>` لا يُستخدم كـ`T`. يُقرأ فقط بـ`match o:` بفرعين: `some(name):` ثم `none:`، و`name` من نوع `T`.
- **المقارنة:** `==`/`!=`، و`o == none` يفحص الغياب. لا ترتيب.
- **الخرج:** `irq run` يطبع `some(v)` كـ`v`، و`none` كـ`null`.

## 15. الـmaps

- **النوع:** `map<K, V>`. `K` واحد من `str` و`i32` و`i64` و`u32` و`u64`، و`V` أي نوع يصلح عنصراً في قائمة. الكتابة `map<K, V>` بمسافة واحدة بعد الفاصلة فقط.
- **الترتيب:** الـmap مرتبة بالمفتاح دائماً، فـ`keys` و`values` والخرج متطابقة بكل تشغيل.
- **الحرفي:** `{}` (نوعه من السياق مثل `[]`)، و`{k: v, k2: v2}` بلا مسافة قبل `:` ومسافة بعدها. والمفتاح الحرفي لا يتكرر.
- **الدوال:**
  - `lookup(m, k) -> opt<V>`: الطريقة الوحيدة للقراءة.
  - `put(m, k, v)` يضيف أو يستبدل.
  - `remove(m, k)` لا يفشل إذا كان المفتاح غائباً.
  - `has(m, k) -> bool`.
  - `keys(m) -> list<K>` و`values(m) -> list<V>` بترتيب المفتاح.
  - `len(m)`.
- **التحديث في المكان:** `m = put(m, k, v)` و`m = remove(m, k)` بنفس المتغير.
- **ممنوع:** `m[k]` (يُقترح `lookup`)، و`for` على map مباشرة (يُقترح `keys`/`values`)، والترتيب `<`.
- **الأسماء المدمجة:** `put` و`remove` و`lookup` و`has` و`keys` و`values` لا تكون أسماء دوال للمستخدم.
- **الخرج:** `irq run` يطبع الـmap كـJSON object بترتيب المفتاح، والمفاتيح العددية نصوص (`{"3":"a"}`).

## 16. JSON

- **`encode_json(v) -> str`** لأي قيمة تصلح عنصراً في قائمة.
- **`decode_json(text)`** يأخذ نوعه من السياق فقط: `let x: T = try decode_json(text)`، أو `return ok(try decode_json(text))`، أو إسناد. ويفشل بـ`InvalidData`. وبلا سياق (أو مع `match`) خطأ ترجمة.
- **الأشكال:**
  - الأعداد والـ`bool` والنص كما هي؛
  - القائمة مصفوفة؛
  - الـstruct object بكل الحقول بترتيب التعريف؛
  - `opt` القيمة أو `null`؛
  - الـmap object بترتيب المفتاح، والمفاتيح العددية نصوص؛
  - الـvariant `"V"` أو `{"V": {...}}`.
- **القراءة صارمة.** كل هذه `InvalidData`:
  - نص ليس قيمة JSON واحدة، أو مفتاح مكرر؛
  - عدد بكسر أو أُس، أو عدد خارج النوع؛
  - مفتاح map عددي بغير شكله القانوني (`"07"` و`"-0"`)؛
  - حقل ناقص ليس `opt` (الناقص `opt` يصير `none`)، أو حقل غير معروف؛
  - variant غير معروف أو بشكل خاطئ.
- **التطابق:** الـbackend والمفسّر ينفذان نفس القواعد، ويختبرهما اختبار تفاضلي.

## 17. الطرفية والبيئة والوقت (W1)

- **قدرات جديدة** مثل `Dir`: `Stdout`، و`Stderr`، و`Stdin`، و`Env`، و`Clock`. يمنحها المضيف فقط كمعاملات، ولا تُبنى ولا تُخزن في struct أو list أو map أو opt، ولا تُقارن، ولا يُسمى بأسمائها struct أو enum.
- **الدوال:**

| الدالة | النتيجة | الفشل | الأثر |
| --- | --- | --- | --- |
| `print(Stdout\|Stderr, str)` | `()`، النص كما هو | `IoError` | `writes: io` |
| `read_line(Stdin)` | `opt<str>` بلا فاصل السطر، `none` بنهاية الإدخال | `IoError`، `InvalidData` | `reads: io` |
| `read_all(Stdin)` | `str` | `IoError`، `InvalidData` | `reads: io` |
| `env_var(Env, str)` | `opt<str>` (غير موجود أو ليس Unicode = `none`) | | `reads: env` |
| `now_ms(Clock)` | `i64` ميلي ثانية منذ 1970 UTC | | `reads: clock` |

- **الآثار:** `reads:` تقبل `none` أو أي من `clock` و`env` و`fs` و`io`. و`writes:` تقبل `fs` و`io`. مفصولة بـ`, `، وكل مورد مرة واحدة. وتنتقل عبر الاستدعاءات، والعقود لا تؤدي IO.
- **البرنامج:** `pub fn main` معاملاته قدرات فقط، ومعها اختيارياً `args: list<str>` أخيراً. ويرجع `()` (اختيارياً `| err(...)`).
- **البناء:** `irq build --bin f.irq out` يبني برنامجاً تنفيذياً خرجه خرج البرنامج فقط. الخطأ المعلن يطبع `error: Name` على stderr بكود 1، والـtrap يطبع `trap: Name` بكود 3.
- **التشغيل:** `irq run`/`irq interpret` يمنحان القدرات تلقائياً، ويمرران stdin، ويطبعان سطر JSON بعد خرج البرنامج.

## 18. الدوال العامة (generics)

- **الإعلان:** `fn f<T, U>(...)`: قائمة أسماء بعد اسم الدالة مباشرة، بلا مسافات إلا واحدة بعد كل فاصلة. الاسم يبدأ بحرف كبير، ولا يكون اسم نوع موجود، ولا يتكرر، ولازم يظهر في نوع معامل أو في نوع الإرجاع.
- **الجسم يُفحص مرة وحدة** و`T` مجهول. قيمة من نوع `T` تُخزن وتُمرر وتُرجع، وتدخل في `list<T>` و`opt<T>` وقيمة `map<K, T>`، وتُقارن بـ`==`/`!=`، وتُعطى لـ`encode_json`. أي عملية غيرها (حساب، `<`، حقول، `match` على variants) خطأ، إلا اللي يسمح بيه قيد.
- **القيود:** قيدين بس، بلا traits يكتبها المبرمج. `<T: Ordered>` يسمح بـ`<` `<=` `>` `>=` و`sort` و`min` و`max` ومفتاح `sort_by`، و`T` بالاستدعاء يكون نوع صحيح أو `dec` أو `f64` أو `str`. `<T: Number>` يسمح بكل هذا وبـ`+` `-` `*` و`sum` (مو `/` ولا `%`)، و`T` بالاستدعاء يكون نوع صحيح أو `dec` أو `f64`. قيمة `T` تنجمع بس ويا `T` (`x + 1` خطأ). والـOverflow يوقف البرنامج حسب النوع الحقيقي، بالمفسّر وبالـRust. ومعامل `U: Number` يصلح وين ما ينطلب `Ordered` أو `Number`، و`U: Ordered` يصلح بس لـ`Ordered`.
- **الاستدعاء يقرر `T`:** المعاملات اللي نوعها معروف بذاتها تقرر الأنواع بالترتيب، وأول قرار يُعتمد. المعاملات اللي تاخذ نوعها من السياق (`[]`، `none`، الأعداد وتعابيرها الثابتة، `some(...)` و`try` حولها) ما تقرر، وتُفحص بعدين على النوع المقرر. إذا بقى نوع ما تقرر، يقرره النوع المتوقع من السياق (`let e: list<u64> = empty()`)، وإلا فالاستدعاء خطأ.
- **قيود:**
  - `T` يكون فقط نوع قيمة يصلح عنصر قائمة، فما يكون `()` ولا `Dir` ولا قدرة.
  - الاستدعاء اللي ينتج `opt<opt<...>>` خطأ.
  - مفتاح الـmap ما يكون `T`.
  - `decode_json` والاستعلامات لنوع فيه `T` مرفوضة.
  - `main` ما تكون عامة.
  - `irq run`/`irq interpret` ما يشغلان دالة عامة مباشرة.
- **الوحدات:** الدالة العامة `pub` تُستدعى من وحدة أخرى مثل أي دالة (`util.first(xs)`).
- **التنفيذ:** المفسّر يشغّل الدالة كما هي، والـbackend يولّد دالة Rust عامة. ويغطيهما الاختبار التفاضلي عبر `examples/generics.irq`.
- **الـstructs العامة:** `struct Page<T>` أو `pub struct Pair<A, B>`: أسماء تبدأ بحرف كبير، بلا قيود، وكل اسم يستخدمه حقل. النوع ينكتب دايماً ويا أنواعه: `Page<Order>` و`list<Page<str>>` و`shop.Page<Order>`، و`Page` لحاله خطأ. البناء `Page(items: xs, number: 0)` يقرر `T` من الحقول اللي نوعها معروف، وإذا ما قررته (`items: []`) يقرره النوع المتوقع، وإلا فهو خطأ. حقل `Page<Order>` نوعه بـ`Order` مكان `T`. الـstruct العامة ما تكون صف بقاعدة البيانات، وما تحتوي نفسها إلا عبر قائمة، والـ`pub fn` ما تكشف struct خاصة حتى لو كانت نوع معامل (`Page<Secret>`). المفسّر يشغلها كقيمة عادية، والـbackend يولّد struct Rust عامة، والـOpenAPI يسمّي مخططها `Page_Order`.
- **الـenums العامة:** `enum Tree<T>` أو `pub enum Either<A, B>`: نفس قواعد أسماء الـstruct العامة، وكل اسم يستخدمه حقل بـvariant واحد على الأقل. النوع ينكتب ويا أنواعه (`Tree<i64>`، `m.Tree<str>`). الـvariant يقرر `T` من حقوله اللي نوعها معروف، وإلا من النوع المتوقع: نوع الـ`let` أو الإرجاع أو عنصر القائمة أو الطرف الثاني من `==`؛ وإذا ما اكو، خطأ (`match Leaf:`). بالـ`match` على `Tree<i64>`، حقول الفرع `Node(n)` بـ`i64` مكان `T`. الـJSON مثل أي enum، والـOpenAPI يسمّي المخطط `Tree_i64`. المفسّر يشغلها كقيمة عادية، والـbackend يولّد enum Rust عامة.

## 19. الأنواع الجديدة (newtypes)

- **الإعلان:** `type Name = base` أو `pub type Name = base`، والأساس واحد من `i32` `i64` `u32` `u64` `bool` `str` `dec` `f64`. وممكن السطر اللي بعده يكون `  check: <تعبير>` (`check` خاصة بهذا المكان بس، وبباقي الأماكن اسم عادي): شرط `bool` على `value` (نوعه الأساس)، بلا آثار ولا أخطاء معلنة.
- **النوع منفصل:** `Email` ما يختلط ويا `str` ولا ويا نوع جديد ثاني بنفس الأساس، بالاتجاهين.
- **البناء:** `Email(x)` دالة مولّدة بنفس الاسم. بلا `check` ترجع `Email`؛ ويا `check` ترجع `Email | err(InvalidValue)`.
- **القراءة:** `e.value` يرجع الأساس. ما اكو حقل غيره، والتعيين `e.value = ...` خطأ.
- **الترتيب:** النوع الجديد على عدد أو `str` أو `dec` يقبل `<` و`sort` مثل أساسه.
- **الحدود:** JSON والنماذج ومسارات الطلبات واستعلاماتها وصفوف قاعدة البيانات كلها تشغّل البناء، فالفحص يصير دايماً. قيمة ترفضها الحدود: جسم أو نموذج أو استعلام → `400 InvalidData` ويا اسم الحقل؛ مسار → `404`.
- **التمثيل:** بالـJSON والـOpenAPI وقاعدة البيانات هو أساسه. المفسّر يمثّله بقيمة أساسه، والـbackend يولّد tuple struct بـRust.
- **الأسماء:** اسم النوع الجديد ما يكون اسم دالة أو struct أو enum موجود.

## 20. الأعداد العشرية الثنائية `f64`

- **القيم:** عدد IEEE 754 بـ64-bit، بس **منتهٍ دايماً**: ما اكو NaN ولا ما لا نهاية، و`-0.0` هو `0.0`. لهذا `==` و`<` و`sort` والمفاتيح بالـJSON ثابتة ومتطابقة بالمفسّر والـbackend.
- **الـliterals:** literal عشري (`9.81`) يصير `f64` إذا السياق `f64` (نوع `let` أو حقل أو معامل أو الطرف الثاني من عملية)، وإلا فهو `dec`. الـliteral اللي بيه أُس (`1e-9`, `6.02e23`, `1E5`) دايماً `f64`، ولازم يكون منتهي. الـliteral الصحيح ما يصير `f64` أبداً: `2.0` مو `2`.
- **ما يختلط:** `f64` ما يختلط ويا الأعداد الصحيحة ولا ويا `dec`. التحويل: `to_f64(n)` من أي عدد صحيح أو `dec` يعطي أقرب `f64`؛ و`to_i32/to_i64/to_u32/to_u64(x)` يقطع نحو الصفر ويفشل بـ`Overflow` إذا خارج المجال (يحتاج `try`/`match`). ما اكو تحويل من `f64` إلى `dec`.
- **الحساب:** `+ - * /` والسالب الأحادي. النتيجة غير المنتهية trap `Overflow`، والقسمة على `0.0` trap `DivisionByZero`. ما اكو `%`. `x == y` يقارن القيمة.
- **الدوال:** `floor` `ceil` `trunc` `round` (النص بعيد عن الصفر) و`exp` و`sin` `cos` `tan` و`atan2(y, x)` ترجع `f64` (والنتيجة غير المنتهية trap `Overflow`). `sqrt` (تحت الصفر) و`ln` و`log10` (عند الصفر أو تحته) و`pow` (نتيجة غير منتهية) و`parse_f64` تفشل بـ`InvalidNumber`. `format_f64(x, n)` بـ`n` literal من 0 إلى 17 يكتب `n` منازل بالضبط، وما يكتب `-0.00`. `to_str(x)` يكتب أقصر نص يرجع لنفس العدد (`1.0`، `0.1`، `1e21`). و`abs` و`min` و`max` و`sum` و`sort` و`sort_by` مثل باقي الأعداد.
- **الحدود:** بالـJSON رقم (`1e400` مرفوض). بالنماذج والاستعلامات والمسارات نص يقراه `parse_f64`. بقاعدة البيانات `REAL` بـSQLite و`DOUBLE PRECISION` بـPostgreSQL، و`AVG` يرجع `f64`. ما يكون مفتاح map. `irq verify` ما يثبت شي عن `f64`.
- **التنفيذ:** المفسّر والـbackend يشتركون بملف واحد (`f64_runtime.rs`). الدوال الرياضية من مكتبة النظام، فآخر رقم من `sin` أو `exp` ممكن يختلف بين أنظمة التشغيل، بس البرنامج المترجم والمفسّر على نفس الجهاز يتطابقون. يغطيه الاختبار التفاضلي عبر `examples/science.irq`.
- **تغيير:** أسماء الدوال `floor` `ceil` `round` `trunc` `sqrt` `ln` `log10` `exp` `sin` `cos` `tan` `pow` `atan2` `to_f64` `parse_f64` `format_f64` صارت محجوزة للدوال المدمجة.

## 21. الثوابت

- **الإعلان:** `const NAME: T = value` أو `pub const ...` بالمستوى الأعلى. الاسم `UPPER_SNAKE_CASE`، والقيمة literal: عدد (ممكن سالب)، نص، `true`/`false`، `dec` أو `f64`، أو قائمة منها.
- **الاستخدام:** بالاسم بنفس الوحدة، و`m.NAME` من وحدة تستخدم `m` (بس `pub const`).
- **الأسماء:** ما يكون متغير أو معامل باسم ثابت.
- **القيمة تُفحص على نوعها** مثل `let`: `const MAX: u32 = -1` خطأ ترجمة.

## 22. الاختبارات

- **الإعلان:** `test "اسم"` ثم `body:` بنفس ملف الكود. الاختبار يُفحص كدالة بلا معاملات ترجع `()`، وما يحتاج `return` بالآخر، وما بيه أقسام غير `body`.
- **`assert(c)`** موجودة بالاختبارات بس. الـ`false` يفشّل الاختبار.
- **`irq test f.irq`** يشغّل كل الاختبارات بالمفسّر ويطبع JSON: `passed` و`failed` و`reason` لكل فشل (`an assert was false`، `trapped: Name`، `returned err(Name)`)، ويخرج بـ1 إذا فشل أي اختبار.
- **البناء:** `irq build` و`irq emit-rust` ما يضمّنون الاختبارات.
- **irq-web:** الاختبار اللي أول سطر بيه `db: fresh` ياخذ `db: Db` جديدة ويا migrations التطبيق، ويشغّله `irq web test` بس.

## 23. الأعداد العشرية الدقيقة `dec`

- **القيم:** 6 منازل عشرية بالضبط، ومجالها ±10^20. `0.1 + 0.2 == 0.3`.
- **الحساب:** `+` و`-` والمقارنة دقيقة. `*` و`/` تقرّب المنزلة السابعة half-to-even. الخروج عن المجال trap `Overflow`، والقسمة على صفر trap `DivisionByZero`. ما اكو `%`.
- **ما يختلط:** ويا الأعداد الصحيحة ولا ويا `f64`: `price * to_dec(n)`. الـliteral العشري `dec` افتراضياً (§20)، والصحيح ما يصير `dec` (`0.0` مو `0`).
- **الدوال:** `to_dec(n)` من أي عدد صحيح؛ `int_part(d) -> i64` نحو الصفر، تفشل بـ`Overflow`؛ `parse_dec(s)` تفشل بـ`InvalidNumber` (أرقام، وأكثر شي 6 منازل)؛ `round_dec(d, p)` و`format_dec(d, p)` بـ`p` literal من 0 إلى 6 (half-to-even، و`format_dec` يكتب `p` منازل بالضبط)؛ `to_str(d)` أقصر نص دقيق؛ و`abs` `min` `max` `sum` `sort`.
- **الحدود:** بالـJSON رقم يُقرأ من نصه بالضبط. بقاعدة البيانات نص (`TEXT`).

## 24. النصوص

- `str` نص Unicode، و`len` والمواقع بالحروف (code points). `+` يدمج، و`==` والترتيب `<` بترتيب كود الحروف. الـliteral سطر واحد، والهروب `\n` `\t` `\"` `\\`.
- **الدوال:** `len`، `char_at`، `code_at`، `slice` (§8)؛ `split(s, sep)`؛ `contains` و`starts_with` و`ends_with` ترجع `bool`؛ `index_of(s, part) -> opt<u64>`؛ `replace(s, from, to)` (الـ`from` الفارغ ما يغيّر شي)؛ `trim(s)`؛ `upper(s)` و`lower(s)` (Unicode)؛ `join(parts, sep)`؛ `parse_i64(s)` تفشل بـ`InvalidNumber`؛ `to_str(x)`.

## 25. الوقت

- الوقت `i64`: ميلي ثانية من 1970-01-01 UTC، مثل `now_ms(clock)`.
- `format_time(ms, pattern) -> str` و`parse_time(text, pattern) -> i64` تفشل بـ`InvalidTime` إذا النص ما يطابق النمط بالضبط أو التاريخ مو حقيقي. بالنمط: `YYYY` `MM` `DD` `hh` (00-23) `mm` `ss` `SSS`، وأي حرف ثاني يمثّل نفسه.
- `weekday(ms) -> u32`: 1 الاثنين إلى 7 الأحد. كله UTC، والتوقيت المحلي بالجمع (بغداد +3 ساعات).

## ملحق: جداول من المترجم نفسه

هذا الملحق يتولّد من جداول المترجم (`irq-ast` و`irq-diagnostics`)، واختبار `crates/irq-cli/tests/spec_appendix.rs` يفشل إذا اختلف عنها.

<!-- generated by crates/irq-cli/tests/spec_appendix.rs: begin -->

### أ. الكلمات المحجوزة

`and` `as` `body` `bool` `break` `const` `continue` `dec` `else` `enum` `ensures` `err` `errdef` `f64` `false` `fn` `for` `i32` `i64` `if` `in` `let` `match` `mod` `mut` `none` `not` `null` `ok` `old` `opt` `or` `parallel` `pass` `pub` `reads` `requires` `Result` `return` `some` `str` `struct` `test` `true` `try` `type` `u32` `u64` `use` `while` `writes`

ما تكون اسم متغير ولا معامل ولا دالة ولا نوع، بس تصلح اسم حقل struct أو variant.

### ب. الدوال المدمجة وأخطاؤها وآثارها

| الدالة | تفشل بـ | `reads` | `writes` |
| --- | --- | --- | --- |
| `abs` | `Overflow` |  |  |
| `any` |  |  |  |
| `append_bytes` | `NotFound` `Denied` `InvalidPath` `IoError` `InvalidData` |  | `fs` |
| `append_f32s` | `NotFound` `Denied` `InvalidPath` `IoError` `InvalidData` |  | `fs` |
| `append_i32s` | `NotFound` `Denied` `InvalidPath` `IoError` `InvalidData` |  | `fs` |
| `assert` |  |  |  |
| `atan2` |  |  |  |
| `ceil` |  |  |  |
| `char_at` | `OutOfBounds` |  |  |
| `checked_add` | `Overflow` |  |  |
| `checked_div` | `DivisionByZero` `Overflow` |  |  |
| `checked_mul` | `Overflow` |  |  |
| `checked_rem` | `DivisionByZero` `Overflow` |  |  |
| `checked_sub` | `Overflow` |  |  |
| `code_at` | `OutOfBounds` |  |  |
| `contains` |  |  |  |
| `cos` |  |  |  |
| `decode_json` | `InvalidData` |  |  |
| `delete_upload` | `NotFound` |  | `uploads` |
| `download` | `NotFound` | `uploads` |  |
| `element` |  |  |  |
| `encode_json` |  |  |  |
| `end_session` | `DbError` |  | `db` |
| `ends_with` |  |  |  |
| `env_var` |  | `env` |  |
| `error_message` |  |  |  |
| `every` |  |  |  |
| `execute` | `DbError` |  | `db` |
| `exp` |  |  |  |
| `file_size` | `NotFound` `Denied` `InvalidPath` | `fs` |  |
| `filter` |  |  |  |
| `first_where` |  |  |  |
| `floor` |  |  |  |
| `format_dec` |  |  |  |
| `format_f64` |  |  |  |
| `format_time` |  |  |  |
| `fragment` |  |  |  |
| `from_utf8` | `InvalidData` |  |  |
| `get` | `OutOfBounds` |  |  |
| `has` |  |  |  |
| `has_role` |  |  |  |
| `hash_password` |  |  |  |
| `http_get` | `HttpError` | `net` |  |
| `http_get_with` | `HttpError` | `net` |  |
| `http_post` | `HttpError` |  | `net` |
| `http_post_stream` | `HttpError` |  | `events` `net` |
| `http_post_with` | `HttpError` |  | `net` |
| `index_of` |  |  |  |
| `insert` | `DbError` |  | `db` |
| `int_part` | `Overflow` |  |  |
| `issue_token` | `DbError` |  | `db` |
| `join` |  |  |  |
| `keys` |  |  |  |
| `len` |  |  |  |
| `list_dir` | `NotFound` `Denied` `InvalidPath` | `fs` |  |
| `listen` |  | `events` |  |
| `ln` | `InvalidNumber` |  |  |
| `log10` | `InvalidNumber` |  |  |
| `lookup` |  |  |  |
| `lower` |  |  |  |
| `map` |  |  |  |
| `max` |  |  |  |
| `min` |  |  |  |
| `now_ms` |  | `clock` |  |
| `page` |  |  |  |
| `parse_dec` | `InvalidNumber` |  |  |
| `parse_f64` | `InvalidNumber` |  |  |
| `parse_i64` | `InvalidNumber` |  |  |
| `parse_time` | `InvalidTime` |  |  |
| `path_exists` | `Denied` `InvalidPath` | `fs` |  |
| `pow` | `InvalidNumber` |  |  |
| `print` | `IoError` |  | `io` |
| `publish` |  |  | `events` |
| `push` |  |  |  |
| `put` |  |  |  |
| `query` | `DbError` | `db` |  |
| `query_one` | `NotFound` `DbError` | `db` |  |
| `query_opt` | `DbError` | `db` |  |
| `query_page` | `DbError` | `db` |  |
| `range` |  |  |  |
| `read_all` | `IoError` `InvalidData` | `io` |  |
| `read_bytes` | `NotFound` `Denied` `InvalidPath` `InvalidData` | `fs` |  |
| `read_f32s` | `NotFound` `Denied` `InvalidPath` `InvalidData` | `fs` |  |
| `read_i32s` | `NotFound` `Denied` `InvalidPath` `InvalidData` | `fs` |  |
| `read_line` | `IoError` `InvalidData` | `io` |  |
| `read_secret` |  | `secrets` |  |
| `read_text` | `NotFound` `Denied` `InvalidPath` `InvalidData` | `fs` |  |
| `redeem_token` | `InvalidToken` `DbError` |  | `db` |
| `redirect` |  |  |  |
| `remove` |  |  |  |
| `replace` |  |  |  |
| `reverse` |  |  |  |
| `round` |  |  |  |
| `round_dec` |  |  |  |
| `sandbox_check` |  |  |  |
| `sandbox_run` |  |  |  |
| `sandbox_verify` |  |  |  |
| `save_upload` |  |  | `uploads` |
| `script` |  |  |  |
| `send_mail` | `InvalidMail` |  | `mail` |
| `set` | `OutOfBounds` |  |  |
| `sign_in` |  |  |  |
| `sign_out` |  |  |  |
| `sin` |  |  |  |
| `slice` | `OutOfBounds` |  |  |
| `sort` |  |  |  |
| `sort_by` |  |  |  |
| `split` |  |  |  |
| `sqrt` | `InvalidNumber` |  |  |
| `start_session` | `DbError` |  | `db` |
| `starts_with` |  |  |  |
| `stylesheet` |  |  |  |
| `subdir` | `NotFound` `Denied` `InvalidPath` | `fs` |  |
| `sum` |  |  |  |
| `tan` |  |  |  |
| `text` |  |  |  |
| `thumbnail` | `NotFound` `InvalidImage` |  | `uploads` |
| `to_dec` |  |  |  |
| `to_f64` |  |  |  |
| `to_i32` | `Overflow (إذا يخسر)` |  |  |
| `to_i64` | `Overflow (إذا يخسر)` |  |  |
| `to_str` |  |  |  |
| `to_u32` | `Overflow (إذا يخسر)` |  |  |
| `to_u64` | `Overflow (إذا يخسر)` |  |  |
| `trim` |  |  |  |
| `trunc` |  |  |  |
| `trusted_html` |  |  |  |
| `upload_name` |  |  |  |
| `upload_size` |  |  |  |
| `upload_type` |  |  |  |
| `upper` |  |  |  |
| `user_id` |  |  |  |
| `values` |  |  |  |
| `verify_password` |  |  |  |
| `weekday` |  |  |  |
| `write_bytes` | `NotFound` `Denied` `InvalidPath` `IoError` `InvalidData` |  | `fs` |
| `write_text` | `NotFound` `Denied` `InvalidPath` `IoError` |  | `fs` |

### ج. أسماء الأخطاء والـtraps

- **أخطاء الدوال المدمجة:** `Overflow` `DivisionByZero` `OutOfBounds` `InvalidNumber` `NotFound` `Denied` `InvalidPath` `InvalidData` `IoError` `DbError` `HttpError` `InvalidMail` `InvalidToken` `InvalidImage` `InvalidTime`.
- **خطأ بناء النوع الجديد ويا `check`:** `InvalidValue`.
- **traps:** `Overflow` `DivisionByZero` `OutOfBounds` `ContractViolation` (الثلاثة الأولى أخطاء أيضاً عند `checked_*` و`get` وغيرها).

### د. القدرات والموارد

- **القدرات:** `Dir` `Stdout` `Stderr` `Stdin` `Env` `Clock` `Db` `CurrentUser` `Secrets` `Http` `Uploads` `Mail` `Events` `Sandbox`.
- **`reads:`** `clock` `db` `env` `events` `fs` `io` `net` `secrets` `uploads` (أو `none`).
- **`writes:`** `db` `events` `fs` `io` `mail` `net` `uploads` (أو `none`).

### هـ. أكواد التشخيص

| الكود | النوع | السبب المعتاد |
| --- | --- | --- |
| `E0001` | lexical | file larger than 1 MiB |
| `E0002` | lexical | bad character, tab, unterminated string, comment after code |
| `E0003` | lexical | more than 100,000 tokens |
| `E0100` | parse | malformed statement or declaration, bad indentation |
| `E0101` | parse | malformed expression, reserved word used as a name |
| `E0102` | parse | nesting too deep |
| `E0200` | type | unsupported construct, private type exposed |
| `E0201` | type | duplicate name |
| `E0202` | type | unreachable code |
| `E0203` | type | wrong return form or unused result |
| `E0204` | type | type mismatch in an expression, unhandled fallible call |
| `E0205` | type | unknown name, function or module |
| `E0206` | type | assignment to an immutable variable |
| `E0207` | type | a path without `return` |
| `E0208` | type | duplicate function |
| `E0209` | type | non-`bool` condition |
| `E0300` | codegen | unknown entry function, argument type not runnable |
| `E0301` | backend | `rustc` failed |
| `E0400` | io | cannot read the input file |
| `E0401` | backend | `rustc` not installed |
| `E0402` | io | cannot write the built program |
| `E0403` | usage | wrong command line |
| `E0600` | web | irq-web app error: routes, settings, migrations |

<!-- generated: end -->
