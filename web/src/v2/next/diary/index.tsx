import { DiarySurface } from '../../surfaces/Diary';
import { Sky } from '../Sky';
import './diary-next.css';

/** The Diary in the new front end: today's page, which asks front() itself and then has the top and the foot of this folder, with tonight's moon behind every place of it.
 *  The moon comes from the date alone. Nothing of the Diary is handed to it, and no light of a task shows there. The cover while she is locked stands around it (the frame). */
export function NextDiary() {
  return <div className="nd-ground" data-diary-ground=""><Sky picture="moon" /><DiarySurface /></div>;
}
