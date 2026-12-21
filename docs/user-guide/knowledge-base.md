# Knowledge Base

Write down what your employees should know: rules, prices, how things are done.
They look it up while they work and are asked to name the document they used.

## Add a document

1. Open **Company > Knowledge Base** and pick the company with the company picker.
2. Choose **Add a document**.
3. Give it a **Name** and type or paste the **Text**, or choose **Use a text file**.
4. Under **Who can read it**, choose everyone in the company, one department, or
   the employees you pick.
5. Choose **Save**.

Text files such as .txt, .md and .csv work. PDF and Word files cannot be read
yet: copy the text and paste it. A document can hold up to 200,000 characters,
and a company up to 500 documents.

Passwords and keys do not belong here. Text that holds a recognised one is not
saved. Something that only looks like one is replaced with `[redacted]`, and the
app tells you.

## Find, change, delete

Type in the search box to look through the text of all documents. Open a document
to read, edit or delete it. A deleted document is gone from the search at once. It
is still in backups you made before.

## Who gets to read what

- An employee can read a document only while they work in the company, are not
  suspended, and are among its readers. This is checked every time they search or
  read, so a change applies at once.
- If you remove a department, its documents are read by nobody until you choose
  new readers. The list marks them.
- What an employee reads is sent to the AI service that employee works with, and
  they can repeat it to others.
- Employees who work through an app such as Claude Code, or who have no tools,
  cannot search. They are given up to three passages that fit the task or message.
- Other people who use this app and may only look at the company see the documents
  for the whole company, not the ones kept to a department or to chosen employees.
- In the record of an employee's work, those people see that a document was
  used, but not its text, whichever document it was. An employee's own answer and
  notes stay readable and may repeat what a document says.

## In a company setup file

A company's setup file holds its documents and who can read them, as they are
written. Read it before you give it to someone else. Documents you may not open
are left out, and so are those that do not fit: all documents of one file
together can be about 28 MB.

When you import the file, every document is checked like one you add yourself.
One that holds a password or key, or is too long, is not imported, and the review
says so. You can leave out any other document there. A document whose readers did
not come along is read by nobody until you choose new ones.

## Which documents an answer was given

Under a chat answer, and under **Result** in the record of a run, the app lists
the documents it really handed to the employee for that work. This comes from
the app's own record, not from the employee's words.

- Choose a document to open it with the passages that were handed over marked.
- **changed since** or **deleted since** means the document is no longer what the
  employee was given.
- When two documents have the same name, the date each was saved is shown.
- A warning appears when the text names a source the employee was not given.

The list says what the employee received. It does not say the answer is right, or
that the employee used the document: open it and compare.
