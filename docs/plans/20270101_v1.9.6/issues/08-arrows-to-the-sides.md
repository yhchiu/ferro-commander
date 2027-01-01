# 08. To the first and last item with the arrows to the sides

In the list with details the left and right arrows do nothing. Now they go to the first and to the
last item, like Home and End.

- With Shift they mark on the way, like the other two keys
- While the user types in the filter, they still move in the text
- The brief view and the thumbnails have items at the sides, so nothing changes there. With only
  one column of thumbnails, the arrows go to the item before and after, as with several columns

Tests
- Unit: both keys at the start, in the middle, at the end and in an empty list, for all views
- End to end: with and without Shift, in a list that is longer than the window, and while typing in
  the filter
