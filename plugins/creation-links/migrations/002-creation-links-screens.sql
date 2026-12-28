-- For the operator's screens: newest works first, and reports by their content.
CREATE INDEX creation_links_created ON creation_links (created);
CREATE INDEX creation_links_content ON creation_links (content);
CREATE INDEX creation_links_reports_content ON creation_links_reports (content);
CREATE INDEX creation_links_reports_code ON creation_links_reports (code);
