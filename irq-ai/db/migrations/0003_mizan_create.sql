-- Mizan's knowledge memory: claims with their sources, kept outside any model
-- so that a claim can be traced, graded and corrected by editing a row.
--
-- `grade` (0-100) is how far a source is trusted, from its record; `original`
-- is 1 for the original text (a law, a standard), 0 for one that reports it.
-- `origin` names where a claim first comes from: sources that copy one origin
-- (NIST reprinting the SI definitions) count once, not as independent support.
CREATE TABLE sources (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  reference TEXT NOT NULL,
  grade INTEGER NOT NULL CHECK (grade BETWEEN 0 AND 100),
  original INTEGER NOT NULL CHECK (original IN (0, 1))
);

CREATE TABLE facts (
  id INTEGER PRIMARY KEY,
  topic TEXT NOT NULL,
  keywords TEXT NOT NULL,
  claim TEXT NOT NULL,
  claim_en TEXT NOT NULL,
  source INTEGER NOT NULL REFERENCES sources (id),
  origin TEXT NOT NULL
);

CREATE INDEX facts_topic ON facts (topic);

INSERT INTO sources (id, name, reference, grade, original) VALUES
  (1, 'BIPM', 'The International System of Units (SI Brochure), 9th edition, 2019', 98, 1),
  (2, 'NIST', 'CODATA values of the fundamental physical constants', 95, 0),
  (3, 'CGPM', '3rd General Conference on Weights and Measures (1901), declaration on the standard acceleration of gravity', 96, 1),
  (4, 'دستور جمهورية العراق 2005', 'المادة 124', 98, 1),
  (5, 'CIA', 'The World Factbook: Iraq', 85, 0);

INSERT INTO facts (topic, keywords, claim, claim_en, source, origin) VALUES
  ('speed_of_light', 'سرعة الضوء|speed of light',
   'سرعة الضوء في الفراغ 299,792,458 متر بالثانية بالضبط: قيمة معرَّفة يقوم عليها تعريف المتر.',
   'The speed of light in vacuum is exactly 299,792,458 m/s: a defined value on which the metre rests.', 1, 'si-2019'),
  ('speed_of_light', 'سرعة الضوء|speed of light',
   'سرعة الضوء في الفراغ 299,792,458 متر بالثانية بالضبط: قيمة معرَّفة يقوم عليها تعريف المتر.',
   'The speed of light in vacuum is exactly 299,792,458 m/s: a defined value on which the metre rests.', 2, 'si-2019'),
  ('planck', 'ثابت بلانك|planck',
   'ثابت بلانك 6.62607015 × 10⁻³⁴ جول·ثانية بالضبط، قيمة معرَّفة في النظام الدولي للوحدات منذ 2019.',
   'The Planck constant is exactly 6.62607015 × 10⁻³⁴ J·s, a defined value of the SI since 2019.', 1, 'si-2019'),
  ('avogadro', 'أفوكادرو|افوكادرو|avogadro',
   'ثابت أفوكادرو 6.02214076 × 10²³ لكل مول بالضبط، قيمة معرَّفة في النظام الدولي للوحدات منذ 2019.',
   'The Avogadro constant is exactly 6.02214076 × 10²³ per mole, a defined value of the SI since 2019.', 1, 'si-2019'),
  ('elementary_charge', 'شحنة الإلكترون|الشحنة الأولية|elementary charge|electron charge|charge of an electron|charge of the electron',
   'الشحنة الأولية (مقدار شحنة الإلكترون) 1.602176634 × 10⁻¹⁹ كولوم بالضبط، قيمة معرَّفة في النظام الدولي للوحدات منذ 2019.',
   'The elementary charge (the size of the electron''s charge) is exactly 1.602176634 × 10⁻¹⁹ C, a defined value of the SI since 2019.', 1, 'si-2019'),
  ('boltzmann', 'بولتزمان|boltzmann',
   'ثابت بولتزمان 1.380649 × 10⁻²³ جول لكل كلفن بالضبط، قيمة معرَّفة في النظام الدولي للوحدات منذ 2019.',
   'The Boltzmann constant is exactly 1.380649 × 10⁻²³ J/K, a defined value of the SI since 2019.', 1, 'si-2019'),
  ('standard_gravity', 'تسارع الجاذبية|التعجيل الأرضي|تعجيل الجاذبية|الجاذبية الأرضية|standard gravity|acceleration of gravity|gravitational acceleration',
   'التسارع المعياري للجاذبية 9.80665 متر/ثانية²، قيمة اصطلاحية؛ التسارع الفعلي يختلف قليلاً حسب المكان.',
   'Standard gravity is 9.80665 m/s², a conventional value; the actual acceleration varies a little from place to place.', 3, 'cgpm-1901'),
  ('capital_of_iraq', 'عاصمة العراق|capital of iraq|iraq''s capital|capital city of iraq',
   'بغداد عاصمة جمهورية العراق.',
   'Baghdad is the capital of the Republic of Iraq.', 4, 'iraq-constitution-2005'),
  ('capital_of_iraq', 'عاصمة العراق|capital of iraq|iraq''s capital|capital city of iraq',
   'بغداد عاصمة جمهورية العراق.',
   'Baghdad is the capital of the Republic of Iraq.', 5, 'cia-factbook');
