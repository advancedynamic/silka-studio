# Making an application with Silka Studio

Silka Studio makes desktop applications for Mac, Windows and Linux. You put
components on pages, say where the data comes from, and press Build. You do not
have to program.

On Windows and Linux, press Ctrl where this guide says Cmd.

## 1. Start

The first window asks what your application begins with:

- **Describe your application**: type what it should do and press **Create it**.
  An assistant makes a proposal. See [part 9](#9-ask-the-assistant).
- **A template**: Blank, Form, Dashboard or Admin. Everything can be changed later.
- **Open a project…**: go on with one you have.

Give the project a name and press Enter. A project is a folder. Save with Cmd+S.
If the computer stops before you saved, the Studio offers the unsaved work the
next time.

## 2. The window

- Left: **Components** to put on a page, **Layers** (what is on this page, as a
  list), and **Pages**.
- Middle: the page, as people will see it.
- Right: **Properties** and **Actions** of what you selected, and the
  **Assistant**.
- Below: **Problems**, **Preview**, **Data** and **History**.

Cannot find something? Press Cmd+Shift+P and type what you want to do.

## 3. Put things on a page

1. Drag a component from the left to the page. A line shows where it will go.
2. Double-click a text to change it where it stands. Press Enter when you are done.
3. Drag a component to move it. Pull its handles to change its size.
4. Change everything else at the right side.

Useful keys: Cmd+Z undoes, Cmd+D makes a second one, Delete removes, and Cmd+G
puts what is selected in a row.

The colors of the whole application, its name, its icon and its menu are in
**Project settings…** (Cmd+,). Choose the main color under **Accent**.

## 4. Connect your data

Open **Data** below the page (Cmd+6) and choose under **Add**.

### A database

For PostgreSQL, MySQL, MariaDB and SQL Server.

1. Choose **Database…** and the kind of database.
2. Fill in **Server**, **Database** and **User**. The administrator of the
   database can tell you these.
3. Type the password in the field at the bottom that ends in “for trying”. It is
   kept in the keychain of your computer and never in the project.
4. Press **Test connection**. If the server is in your own network and has no
   encryption, choose **Off** under **Encryption** first.
5. Press **Choose a table**, then **Show the tables**. Click a table to look at
   it, and press **Use this table**. For the next tables press **Add it as more
   data**.

Everybody who gets the application works with the rights of this database user.
Ask for a user that may do only what the application needs.

### A web service

1. Choose **Web service from a description or an answer…**.
2. Press **Choose a file…** and take the description of the service (OpenAPI,
   Swagger or a Postman collection). You can also paste a `curl` command or an
   answer of the service.
3. Look at what was found and press **Add to the data**.
4. If the service needs a key, type it under **Keys for trying**.
5. Under **Requests**, press **Try it** to see the real answer.

### No server

Choose a table on the computer of the user. Every person then has their own
records. Or type a few fixed rows into the project.

## 5. Make pages from the data

Open the data with **Edit…** and press **Make a page from this data**. You get a
page with a list, a search field, and buttons to add, change and delete. It is an
ordinary page, so you can change everything on it.

While you design, the pages show invented example rows. Real records appear in the
preview.

## 6. Figures and charts

1. Drag a **Grid** to a page. It has four figures as an example.
2. Click a figure. Beside **Value** at the right side, open the list of names and
   take, for example, **Number of orders** or **Total of all orders**. Under
   **Show numbers as** you choose whether it is money.
3. Drag a **Bar chart** below it and choose your data under **Data**. The Studio
   fills in fitting names and numbers.

You can also write a formula, as in a spreadsheet: `=orders.count * 2`. If you
have set up the assistant, **Describe it in words…** writes one for you.

## 7. Say what happens

Select a button and open **Actions**. Press **Add an action** and
choose: go to a page, show a message, add a record, ask first, and more. The
actions happen in this order. When one fails, the rest does not happen and the
person sees why.

## 8. Let people sign in

This needs a web service that checks who somebody is.

1. Add the service first, for example with the `curl` command for signing in.
2. In **Data**, press **Signing in…** and turn on **People sign in**.
3. Press **Make the pages**. You get a page to sign in and an account page, and
   all other pages now need signing in.
4. Fill in a name and a password under **Try it** and press the button. If the
   Studio finds the parts it needs in another place of the answer, press **Use these
   parts**.

In **Project settings…** you can choose under **Roles** who may open which page.
This only hides pages. The server itself has to refuse people who may not see
something.

## 9. Ask the assistant

The assistant changes the project for you. It uses a service that you choose, and
you see what is sent before the first question.

1. Open **Assistant** at the right side (Cmd+Shift+A) and press **Choose a
   service…**. Enter the address, the key and the model, press **Test**, then
   **Save**.
2. Type what you want, for example “Add a page for suppliers”, and press **Send**.
3. The proposal is shown on the page, with a list of what changes. Nothing is kept
   yet.
4. Press **Accept** to keep it, or **Discard**. Cmd+Z also takes it back.

Passwords and real records are never sent. Look at the proposal before you accept
it: the assistant can be wrong.

## 10. Several languages

Press Cmd+Shift+P, choose **Languages and translations…**, add a language and type the translations.
**Only what is missing** shows what is left. The application starts in the
language of the computer. The action **Change the language** switches it.

## 11. Try it out

Press **Preview** (Cmd+R). Your application opens in a window of its own, with the
real data. **Changes there are real**: a record you delete in a database is gone.
Changes in the Studio appear in the preview by themselves. The **Preview** list
below the page tells what happened, for example why a service did not answer.

The number at **Problems** says how much there is to look at: mistakes, which stop a
build, and warnings, which do not. Click a problem to go to its place.

## 12. Keep versions

Open **History** (Cmd+8), say what you changed, and press **Save a version**. You
can look at earlier versions and go back to one. This needs the free program Git.

To work with others, enter the address of a shared project under **Sharing**.
**Send** gives them your versions and **Get** brings theirs. If you both changed
the same thing, the Studio asks whose to keep.

## 13. Build

1. Press **Build** (Cmd+B).
2. Choose the systems and the kinds of file. You can make all of them on one
   computer, except the Mac disk image (.dmg), which needs a Mac.
3. Check the name, the version and the folder, and press **Build**.

| For | Give people |
|---|---|
| Mac | the `.dmg`: they open it and drag the application to Applications |
| Windows | the `.exe`: it starts right away, nothing is installed |
| Debian and Ubuntu | the `.deb` |
| any other Linux | the `.tar.gz` |

Without a certificate, Macs and Windows warn people when they open the application
for the first time. If you have a certificate, choose it under **Signing**.

An application with a database or a key asks each person for the password the first
time and keeps it in the keychain of their computer.
