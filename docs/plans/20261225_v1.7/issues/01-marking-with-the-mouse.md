# 01. Marking with the mouse

- A click on an item that is not marked unmarks everything and moves the cursor there. A
  click on a marked item only moves the cursor, so that the marks can be dragged or used
- A click on the empty space of a list unmarks everything in that list
- Ctrl and a click change the mark of one item. If nothing is marked yet, the item that the
  user chose before is marked as well, like in Double Commander and in the Explorer. An
  item where the cursor just happens to be, such as the first one of a folder, is not
- Shift and a click mark everything from the item where the user began to this one, and
  nothing else. A second click with Shift starts at the same item again, so the range can
  become smaller. Ctrl and Shift together add the range to what is marked
- The beginning of a range is the last item that was clicked without Shift, or the cursor
  if the keyboard moved it. It is forgotten in another folder
- Dragging an item that is not marked is about that item only. Today it takes the marked
  ones instead, although the user holds another one
- `/` brings back what a click unmarked, as it already does after Esc. The keys work as
  before
- While a menu is open, a click elsewhere only closes it, so that nobody loses their marks
  that way

The same in all three views, and in mixed lists. The row that leads to the folder above is
never marked.

Tests
- Ranges in both directions, smaller again, added with Ctrl, after sorting and filtering
- In the window: Ctrl and Shift in all views, clicks elsewhere and on empty space, marks
  that come back, dragging a marked and an unmarked item, the other pane keeps its marks
