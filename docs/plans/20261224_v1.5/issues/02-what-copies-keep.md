# 02. What copies keep of the original

- On Linux, a copy gets the extended attributes of the user (`user.*`) and the access lists.
  Without the list, the permissions of the group would allow more than those of the original
- On Windows and Samba, a copy is read-only and hidden like the original. Where the original
  has Unix permissions, these marks are only guesses and not copied
- A file with the mark read-only can be replaced on Windows, once the user has agreed to that
- Copies of programs never run with the rights of others: the bits for that are left out,
  except in archives. The owner is not copied either, so they would mean somebody else
- The dialog for copying can copy what links lead to instead of the links, also inside of
  folders. A link that leads back to a folder that it is in would have no end. It is a
  question, like everything that cannot be copied
- Where something really is, this computer tells. For servers, the program follows the links
  one by one, at most 40 on the way to an item, like Linux

Tests
- Links to files, to folders, to other links, to the same folder twice, to nowhere, to
  themselves, back to the folder, and back in a way that has a longer path in every round:
  all of them on this computer and on a server
- Extended attributes, access lists, special permissions, marks of Windows
- The dialog
