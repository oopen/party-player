import { mount } from 'svelte';
import '../app.css';
import ScreenApp from './ScreenApp.svelte';

const target = document.getElementById('app');
if (target) {
	mount(ScreenApp, { target });
}
