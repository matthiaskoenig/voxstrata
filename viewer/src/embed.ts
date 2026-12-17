// The viewer's element alone, for a page which embeds `<voxstrata-viewer>` among its own content
// (the landing page of the docs): it defines the element and nothing else, unlike the module of
// the viewer's pages (main.ts), which also takes the page's URL parameters and writes the view
// back into the page's URL.
import { register } from './element'

register()
