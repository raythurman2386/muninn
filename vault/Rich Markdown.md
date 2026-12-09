# Rich Markdown

Muninn reads this note with Rune's Markdown renderer. The blocks below show
the syntax that becomes a diagram or typeset math instead of plain source.

## Diagrams

A flowchart:

```mermaid
flowchart TD
    Idea[Idea] --> Draft[Draft]
    Draft --> Review{Review}
    Review -->|changes| Draft
    Review -->|ship| Ship[Ship]
```

A sequence:

```mermaid
sequenceDiagram
    participant Writer
    participant Reader
    Writer->>Reader: Open the note
    Reader->>Writer: Ask a question
    Writer->>Reader: Answer with a link
```

A state machine:

```mermaid
stateDiagram-v2
    [*] --> Draft
    Draft --> Review
    Review --> Draft: revise
    Review --> Done: approve
    Done --> [*]
```

## Formulas

A closed latex fence:

```latex
E = mc^2
```

A closed math fence:

```math
\frac{d}{dx} e^x = e^x
```

Inline math sits on the line: Euler's identity is $e^{i\pi} + 1 = 0$, and
the golden ratio is $\varphi = \frac{1 + \sqrt{5}}{2}$.

Display math gets its own block:

$$
\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}
$$

Prices such as $5 and $6 stay plain text. A shell variable such as `$HOME`
also stays text.
