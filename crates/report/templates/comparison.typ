// Comparison report (RF-06), in Portuguese: two pages, or three when many warnings and criteria
// come together.
//
// `data.json` is `View` in src/view.rs. Every value arrives as finished text; this file only
// lays it out. After changing what the reader sees, raise TEMPLATE_VERSION in src/lib.rs.

#let d = json("data.json")

#let ink = rgb("#1c2733")
#let muted = rgb("#5a6773")
#let line-color = rgb("#d5dbe0")
#let accent = rgb("#0f5c63")
#let tint = rgb("#e9f2f2")
#let caution = rgb("#fbf0d9")

#set document(
  title: d.title,
  author: d.office,
  date: datetime(year: d.date.at(0), month: d.date.at(1), day: d.date.at(2)),
)
#set page(
  paper: "a4",
  margin: (x: 2cm, top: 1.8cm, bottom: 2cm),
  footer: context {
    set text(size: 8pt, fill: muted)
    grid(
      columns: (1fr, auto),
      d.footer,
      [Página #counter(page).display() de #counter(page).final().at(0)],
    )
  },
)
#set text(font: "IBM Plex Sans", size: 10.5pt, lang: "pt", region: "BR", fill: ink)
#set smartquote(enabled: false)
#set par(leading: 0.62em, spacing: 0.9em)
// Columns are separated by padding, not gutters, so the lines between rows are continuous.
#let cells(columns) = (x, y) => (
  left: if x == 0 { 0pt } else { 8pt },
  right: if x == columns - 1 { 0pt } else { 8pt },
  y: 4.6pt,
)
#show table.cell.where(y: 0): set text(weight: 600)

#show heading.where(level: 1): it => block(above: 0pt, below: 11pt, text(20pt, weight: 600, it.body))
#show heading.where(level: 2): it => block(
  above: 17pt,
  below: 8pt,
  sticky: true,
  text(12.5pt, weight: 600, fill: accent, it.body),
)

// Rows separated by a hairline, with a stronger line under the header.
#let rules-between(header: true) = (x, y) => (
  bottom: if header and y == 0 { 0.8pt + ink } else { 0.5pt + line-color },
)

#let pairs(rows) = {
  show table.cell.where(y: 0): set text(weight: 400)
  table(
    columns: (4.7cm, 1fr),
    inset: cells(2),
    stroke: rules-between(header: false),
    ..rows.map(((label, value)) => (text(fill: muted, label), value)).flatten(),
  )
}

// ---------------------------------------------------------------- header

#grid(
  columns: (1fr, auto),
  text(size: 9.5pt, fill: muted, d.office), text(size: 9.5pt, fill: muted, d.semester),
)
#v(10pt)
= Simples puro ou híbrido
#text(12pt)[#d.company · CNPJ #d.cnpj]

#if d.alerts.len() > 0 {
  block(width: 100%, fill: caution, inset: 10pt, above: 12pt, below: 0pt, radius: 3pt, {
    if d.alerts.len() == 1 { d.alerts.at(0) } else {
      list(marker: [•], body-indent: 6pt, spacing: 7pt, ..d.alerts)
    }
  })
}

// ------------------------------------------------------- recommendation

#block(width: 100%, fill: tint, inset: 14pt, above: 12pt, radius: 3pt)[
  #text(size: 9.5pt, fill: accent, weight: 600)[Recomendação do sistema]
  #v(2pt)
  #text(size: 19pt, weight: 600, d.recommendation)
  #v(2pt)
  #d.recommendation_detail

  #if d.decision != none {
    line(length: 100%, stroke: 0.6pt + accent.lighten(55%))
    text(size: 9.5pt, fill: accent, weight: 600)[Decisão do contador]
    v(2pt)
    text(weight: 600, d.decision.regime)
    if d.decision.against_recommendation [, diferente da recomendação]
    [. #d.decision.who. Motivo: #d.decision.reason]
  }
]

#text(size: 9.5pt, fill: muted)[
  No Simples puro, a CBS e o IBS são pagos dentro do DAS. No híbrido, são pagos por fora, e a
  empresa que compra aproveita o crédito inteiro. Este relatório apoia a decisão: a opção pelo
  híbrido é feita no Portal do Simples Nacional, dentro do prazo legal.
]

== Resultado com as vendas do período

#table(
  columns: (1fr, auto, auto, auto),
  inset: cells(4),
  align: (left, right, right, right),
  stroke: rules-between(),
  table.header[][Simples puro][Simples híbrido][Híbrido − puro],
  [Fica na empresa no período], d.pure_result, d.hybrid_result, d.difference,
  [Diferença levada a um ano], [], [], d.annual_difference,
)
#text(size: 9.5pt, fill: muted)[
  Depois das compras e destes tributos, e antes de folha, aluguel e outros custos.
]

== Vendas para empresas

#d.scale.text

// The scale: today's share above the line, the break-even point below it.
#let mark(position, label, above) = {
  let x = float(position) * 1%
  let side = if float(position) > 75 { right } else if float(position) < 25 { left } else { center }
  let shift = if side == center { -50% } else if side == right { -100% } else { 0% }
  place(top + left, dx: x, dy: 16pt, place(center + horizon, circle(
    radius: 4pt,
    fill: if above { accent } else { white },
    stroke: 1.6pt + accent,
  )))
  place(top + left, dx: x, dy: if above { 0pt } else { 25pt }, box(width: 0pt, align(side, {
    let body = text(size: 9pt, weight: 600, label)
    context {
      let w = measure(body).width
      let offset = if side == left { 0pt } else if side == right { -w } else { -w / 2 }
      place(top + left, dx: offset, box(width: w, body))
    }
  })))
}
#block(
  width: 100%,
  height: if d.scale.break_even == none { 22pt } else { 36pt },
  above: 11pt,
  below: 0pt,
)[
  #place(top + left, dy: 14.5pt, rect(width: 100%, height: 3pt, fill: line-color, radius: 1.5pt))
  #if d.scale.break_even != none {
    let from = float(d.scale.break_even) * 1%
    place(top + left, dx: from, dy: 14.5pt, rect(
      width: 100% - from,
      height: 3pt,
      fill: accent.lighten(45%),
      radius: 1.5pt,
    ))
    mark(d.scale.break_even, d.scale.break_even_label, false)
  }
  #mark(d.scale.share, d.scale.share_label, true)
]

#block(breakable: false, above: 14pt)[
  Se essa divisão mudar 10 pontos:
  #table(
    columns: (1fr, auto, auto),
    inset: cells(3),
    align: (left, right, right),
    stroke: rules-between(),
    table.header[Vendas para empresas][Híbrido − puro, por ano][Recomendação],
    ..d.sensitivity.map(row => {
      let share = if row.today [#row.share (hoje)] else { row.share }
      (share, row.annual_difference, row.regime).map(cell => {
        if row.today { text(weight: 600, cell) } else { cell }
      })
    }).flatten(),
  )
]

== Confiança da análise: #d.confidence

#if d.cautions.len() == 0 [
  As notas cobrem um ano, os clientes estão classificados, e a divisão das vendas está longe do
  ponto de empate.
] else {
  list(marker: text(fill: accent, [•]), body-indent: 6pt, spacing: 7pt, ..d.cautions)
}

// ---------------------------------------------------------------- details

// The table and its note only make sense together, so they share a page.
#block(breakable: false, above: 17pt)[
  == De onde vêm os números

  #table(
    columns: (1fr, auto, auto, auto),
    inset: cells(4),
    align: (left + bottom, right + bottom, right + bottom, right + bottom),
    stroke: rules-between(),
    table.header[][Simples puro][Híbrido, vendendo a\ consumidor final][Híbrido, vendendo a\ empresa do regime regular],
    ..d.scenario_rows.map(row => if row.at(0) == "Fica na empresa" {
      row.map(cell => text(weight: 600, cell))
    } else { row }).flatten(),
  )
  #text(size: 9.5pt, fill: muted, d.scenario_note)
]

== O que a análise considera
#pairs(d.assumptions)

== Critérios do contador
#table(
  columns: (7.5cm, 1fr, auto),
  inset: cells(3),
  stroke: rules-between(),
  table.header[Critério][Valor][Definido por],
  ..d.criteria.flatten(),
)

== Regras legais
#d.rules
