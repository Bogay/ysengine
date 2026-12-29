**You choose which files an editor plugin touches.** The editor's Plugins tool lists what each of its plugins may read
and write, with a button to take it away, and `gay pkg allow --editor NAME --read GLOB --write GLOB` sets a list of your
own. It is kept in the editor's folder, out of reach of the projects you open.
