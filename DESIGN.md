# Design

The admin keeps the information architecture of Revive Adserver: the same sections, lists, tabs and
paths. Its look is its own: a dark green band at the top, pale mint pages, orange for what one can do
and for where one is, thin lines instead of boxes.

- **Tokens:** `src/index.css` has all colors (light and dark), radii and fonts. Components only use
  the semantic classes made from them, such as `bg-card` and `text-muted-foreground`.
- **Fonts:** Manrope for titles and large numbers (`font-display`), Inter for everything else. Both are
  part of the build.
- **Components:** `src/components/ui` has the basic ones, built on Radix like shadcn's. Pages use the
  ones in `src/components`: `PageHead`, `DataTable`, `ApiForm` and its rows, `Kpis`, `Loaded`.
- **Layout:** sections in the band, next to the account one is working as and the search. Below 1440
  pixels the sections have a row of their own. The theme is in the user menu. Pages of a section are at
  the side, which is collapsed by the button next to its title. Pages about an item start with the way
  there, its name and its tabs.
- **Forms** have every label at the left and every control at the right, checkboxes too. What the server
  insists on is marked with a star, and nothing else is.
- **Parts of a page** start with a strong line and their title. Only windows, menus and controls have a
  surface of their own.
- **Lists:** what can be added is the only orange button, next to the title. What belongs to a row is
  counted and linked, everything else is in its menu. What can be done with selected rows appears below the
  list. Sorting and filters are remembered until one logs out.
- **Columns** have declared widths, which fit their titles and do not depend on the rows.
- **States** have a shape, a color and a word (`Status`). Colors never stand alone.
- **Numbers** are compared with the period of the same length before, unless the period still goes on.
- **Charts:** one measure in the primary color from zero, a dashed line for the average, and always a
  table with the same numbers, below it or one link away.
- **Logo:** `src/components/logo.tsx` and the icon in `src/assets/favicon.svg`, which is also
  `public/favicon.ico`. Words are traced paths, and the comment in the component says how they are made.
- **Messages** appear at the top, so that they never cover the button that saves.

## Accessibility

`e2e/pages.spec.ts` checks every page with axe in light and dark, at phone width and with 150 % text.

- Text has a contrast of at least 4.5:1, edges of controls 3:1. The focus ring is 2px and opaque.
- Nothing is shown by color alone. Sizes are in `rem`. Reduced motion is respected.
- A window gives the focus back to what opened it.
