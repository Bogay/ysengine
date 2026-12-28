-- ann is an author with the token gh_ann, bo an account with gh_bo.
INSERT INTO accounts (id, name, created) VALUES (1, 'ann', 0), (2, 'bo', 0);
INSERT INTO api_tokens (hash, account, label, created) VALUES
  ('0c9da71cb81b4ba0888f66c28a6c97e53a1107ca1857e44be2678b8525239633', 1, 'test', 0),
  ('1b588f96c5045769d7b5f960923235f27f0d1735d9c648038625f71dd78ffd39', 2, 'test', 0);
INSERT INTO shelf_authors (account, created) VALUES (1, 0);
